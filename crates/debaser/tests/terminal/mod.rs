//! What `live_cadence.rs` and `signals.rs` share: the binary under test, a
//! pseudo-terminal session that notes when each byte arrived, and the
//! processes a run started.
//!
//! **`DEBASER_LIVE_SUBJECT`** names another debaser binary to test instead of
//! the crate's own (`CARGO_BIN_EXE_debaser`), for example a debaser 0.1.x
//! binary built with the test hooks from commit `4a26da8`, the last with the
//! TypeScript tree (see `docs/release.md`, "Fixes to 0.1.x during the Rust
//! port"; a relative path starts at the workspace root). A subject that
//! reports a 0.1.x version gets its recipes in the 0.1.x format, as the
//! parity runner does:
//!
//! ```text
//! DEBASER_LIVE_SUBJECT=/path/to/0.1.x/debaser cargo test --test signals --test live_cadence
//! ```
//!
//! Runs here set none of the parity test hooks (`DEBASER_TEST_CLOCK`,
//! `DEBASER_TEST_FRAMES`, `DEBASER_TEST_FETCH_JOBS`): the view draws on its
//! own timer, as it does for a user.
#![allow(dead_code)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use crate::support::pty::{Pty, Read};
use crate::support::world::{Change, Format, Invocation, Status, World};

/// The variable that names another binary to test.
pub const SUBJECT_VAR: &str = "DEBASER_LIVE_SUBJECT";

/// What the live view writes last to put the terminal back (`term.restore()`
/// of 0.1.x): cursor shown, tab progress cleared, whole-screen scrolling
/// between cursor save and restore, synchronized output ended.
pub const RESTORE: &[u8] = b"\x1b[?25h\x1b]9;4;0;\x07\x1b7\x1b[r\x1b8\x1b[?2026l";
/// A frame starts and ends with these (DEC mode 2026).
pub const SYNC_ON: &[u8] = b"\x1b[?2026h";
pub const SYNC_OFF: &[u8] = b"\x1b[?2026l";
/// The live view's spinner, one glyph per 80 ms.
pub const SPINNER: &str = "⠋⠙⠹⠸⠼⠴⠦⠧⠇⠏";

/// The debaser binary under test.
pub struct Subject {
    pub program: PathBuf,
    pub format: Format,
}

/// `$DEBASER_LIVE_SUBJECT`, or the crate's own binary.
pub fn subject() -> Subject {
    let Some(path) = std::env::var_os(SUBJECT_VAR).filter(|v| !v.is_empty()) else {
        return Subject {
            program: PathBuf::from(env!("CARGO_BIN_EXE_debaser")),
            format: Format::V2,
        };
    };
    let path = PathBuf::from(path);
    let program = if path.is_absolute() {
        path
    } else {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").join(path)
    };
    let out = Command::new(&program)
        .arg("--version")
        .output()
        .unwrap_or_else(|e| panic!("{SUBJECT_VAR}={}: {e}", program.display()));
    let format = if String::from_utf8_lossy(&out.stdout).starts_with("debaser 0.1.") {
        Format::V1
    } else {
        Format::V2
    };
    Subject { program, format }
}

impl Subject {
    /// A fresh test world for this binary.
    pub fn world(&self) -> World {
        World::new(self.format).unwrap_or_else(|e| panic!("the test world: {e}"))
    }

    /// `debaser <args>` in the clone, without a terminal and without test
    /// hooks; panics unless it exits with 0.
    pub fn ok(&self, w: &World, args: &[&str]) {
        let mut inv = Invocation::new(args);
        inv.hooks = false;
        let out = w
            .run(&self.program, &inv)
            .unwrap_or_else(|e| panic!("debaser {}: {e}", args.join(" ")));
        assert_eq!(
            out.status,
            Status::Code(0),
            "debaser {}:\n{}{}",
            args.join(" "),
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
    }
}

/// A change of one file.
pub fn change(file: &str, text: &str) -> Change {
    Change {
        file: Some(file.into()),
        text: Some(text.into()),
        ..Default::default()
    }
}

/// `path` in single quotes for `sh`.
pub fn quoted(path: &Path) -> String {
    format!("'{}'", path.display().to_string().replace('\'', "'\\''"))
}

/// The shell that runs debaser on the terminal. With job control on
/// (`set -m`) it starts debaser as a job, as a user's shell does: debaser
/// leads its own process group, which is the terminal's foreground group,
/// so Ctrl-C reaches it and every child that stayed in its group; and it is
/// not the session leader, so its exit sends no SIGHUP to what it leaves
/// behind. Then the shell prints the exit code.
const JOB: &str = r#"set -m; "$@"; printf '<<exit %s>>' "$?""#;
const EXIT_MARK: &[u8] = b"<<exit ";

/// A run of the binary on a pseudo-terminal, read as it goes.
pub struct Session {
    shell: Pty,
    /// debaser's process id, which is also its process group.
    pub pid: i32,
    out: Vec<u8>,
    /// When each read arrived, with the length of `out` after it.
    reads: Vec<(Instant, usize)>,
    /// The exit code, where the shell's line starts in `out`, and when it arrived.
    end: Option<(i32, usize, Instant)>,
    /// Where to look for the shell's line next.
    scanned: usize,
    closed: bool,
}

impl Session {
    /// Starts `debaser <args>` in the clone on a terminal of `cols` by `rows`,
    /// with the world's environment (no test hooks) plus `env`.
    pub fn start(w: &World, s: &Subject, args: &[&str], env: &[(&str, &str)], cols: u16, rows: u16) -> Session {
        let mut inv = Invocation::new(args);
        inv.hooks = false;
        let mut vars: BTreeMap<String, String> = w.run_env(&inv);
        for (k, v) in env {
            vars.insert(k.to_string(), v.to_string());
        }
        let mut argv = vec![
            "-c".to_string(),
            JOB.to_string(),
            "sh".to_string(),
            s.program.display().to_string(),
        ];
        argv.extend(args.iter().map(|a| a.to_string()));
        let shell = Pty::spawn(Path::new("/bin/sh"), &argv, &w.cwd_of(&inv), &vars, cols, rows)
            .unwrap_or_else(|e| panic!("/bin/sh: {e}"));
        let mut session = Session {
            shell,
            pid: 0,
            out: Vec::new(),
            reads: Vec::new(),
            end: None,
            scanned: 0,
            closed: false,
        };
        // debaser is the shell's only child.
        let shell_pid = session.shell.pid();
        let started = Instant::now();
        let mut looked = started;
        while session.pid == 0 {
            session.pump(Duration::from_millis(5));
            if looked.elapsed() >= Duration::from_millis(50) || looked == started {
                looked = Instant::now();
                if let Some(p) = processes().into_iter().find(|p| p.ppid == shell_pid) {
                    session.pid = p.pid;
                }
            }
            if session.pid == 0 && (session.end.is_some() || started.elapsed() > Duration::from_secs(60)) {
                panic!("debaser did not start; the terminal showed:\n{}", session.shown());
            }
        }
        session
    }

    /// Reads what arrives within `wait`, and notes the exit.
    pub fn pump(&mut self, wait: Duration) {
        if self.closed {
            std::thread::sleep(wait);
            return;
        }
        let mut buf = [0u8; 65536];
        match self.shell.read(&mut buf, wait).expect("reading the terminal") {
            Read::Data(n) => {
                self.out.extend_from_slice(&buf[..n]);
                self.reads.push((Instant::now(), self.out.len()));
                if self.end.is_none() {
                    self.scan();
                }
            }
            Read::Closed => self.closed = true,
            Read::Idle => {}
        }
    }

    /// Looks for the shell's line with the exit code.
    fn scan(&mut self) {
        let Some(at) = find(&self.out, EXIT_MARK, self.scanned) else {
            self.scanned = self.out.len().saturating_sub(EXIT_MARK.len());
            return;
        };
        self.scanned = at;
        let rest = &self.out[at + EXIT_MARK.len()..];
        if let Some(close) = find(rest, b">>", 0) {
            let code = String::from_utf8_lossy(&rest[..close])
                .parse()
                .expect("the shell prints a number");
            self.end = Some((code, at, Instant::now()));
        }
    }

    /// Reads until `done` holds; panics, naming `what`, when debaser ends
    /// first or `limit` passes.
    pub fn until(&mut self, what: &str, limit: Duration, mut done: impl FnMut(&Session) -> bool) {
        let start = Instant::now();
        while !done(self) {
            if let Some((code, _, _)) = self.end {
                panic!(
                    "debaser ended with {code} before {what}; the terminal showed:\n{}",
                    self.shown()
                );
            }
            if start.elapsed() > limit {
                panic!("no {what} within {limit:?}; the terminal showed:\n{}", self.shown());
            }
            self.pump(Duration::from_millis(5));
        }
    }

    /// Reads for `time`.
    pub fn read_for(&mut self, time: Duration) {
        let start = Instant::now();
        while start.elapsed() < time && self.end.is_none() {
            self.pump(Duration::from_millis(5));
        }
    }

    /// Whether the terminal showed `text`.
    pub fn shows(&self, text: &str) -> bool {
        find(&self.out, text.as_bytes(), 0).is_some()
    }

    /// Sends `signal` to debaser alone, as `kill <pid>` does.
    pub fn signal(&self, signal: i32) {
        // SAFETY: kill takes plain integers.
        unsafe { libc::kill(self.pid, signal) };
    }

    /// Sends `signal` to debaser's process group, as `kill -- -<pgid>` and
    /// the terminal do.
    pub fn signal_group(&self, signal: i32) {
        // SAFETY: killpg takes plain integers.
        unsafe { libc::killpg(self.pid, signal) };
    }

    /// Types `bytes` on the terminal.
    pub fn type_bytes(&mut self, bytes: &[u8]) {
        self.shell.write(bytes).expect("typing on the terminal");
    }

    /// Whether debaser has exited.
    pub fn exited(&self) -> bool {
        self.end.is_some()
    }

    /// Waits at most `limit` for debaser to exit, then for the rest of the
    /// output; its exit code and when it exited.
    pub fn finish(&mut self, limit: Duration) -> (i32, Instant) {
        let start = Instant::now();
        while self.end.is_none() {
            if start.elapsed() > limit {
                self.kill();
                panic!(
                    "debaser did not exit within {limit:?}; the terminal showed:\n{}",
                    self.shown()
                );
            }
            self.pump(Duration::from_millis(5));
        }
        // What debaser left behind may hold the terminal open: stop once it is quiet.
        let mut quiet = Instant::now();
        while !self.closed && quiet.elapsed() < Duration::from_millis(300) {
            let before = self.out.len();
            self.pump(Duration::from_millis(10));
            if self.out.len() != before {
                quiet = Instant::now();
            }
        }
        let (code, _, at) = self.end.expect("ended");
        (code, at)
    }

    /// What debaser wrote (and the terminal echoed), without the shell's line.
    pub fn output(&self) -> &[u8] {
        match self.end {
            Some((_, at, _)) => &self.out[..at],
            None => &self.out,
        }
    }

    /// The output with escapes and control characters made visible, for messages.
    pub fn shown(&self) -> String {
        visible(&self.out)
    }

    /// The end of the output, made visible, for messages.
    pub fn tail(&self) -> String {
        let out = self.output();
        visible(&out[out.len().saturating_sub(600)..])
    }

    /// The frames drawn (from `ESC[?2026h` to `ESC[?2026l`), each with the
    /// time its last byte arrived.
    pub fn frames(&self) -> Vec<Frame> {
        let out = self.output();
        let mut frames = Vec::new();
        let mut from = 0;
        while let Some(start) = find(out, SYNC_ON, from) {
            let Some(off) = find(out, SYNC_OFF, start + SYNC_ON.len()) else {
                break;
            };
            let end = off + SYNC_OFF.len();
            let at = self
                .reads
                .iter()
                .find(|(_, len)| *len >= end)
                .map(|(t, _)| *t)
                .expect("every byte arrived in some read");
            frames.push(Frame {
                at,
                text: String::from_utf8_lossy(&out[start + SYNC_ON.len()..off]).into_owned(),
            });
            from = end;
        }
        frames
    }

    /// Kills debaser and every process group below it.
    fn kill(&self) {
        if self.pid <= 0 {
            return;
        }
        // SAFETY: getpgrp has no arguments.
        let own = unsafe { libc::getpgrp() };
        for p in descendants(self.pid) {
            if p.pgid > 1 && p.pgid != own {
                // SAFETY: killpg takes plain integers.
                unsafe { libc::killpg(p.pgid, libc::SIGKILL) };
            }
        }
        // SAFETY: as above; debaser leads its own group.
        unsafe { libc::killpg(self.pid, libc::SIGKILL) };
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        if self.end.is_none() {
            self.kill();
        }
    }
}

/// One frame the live view drew.
#[derive(Clone, Debug)]
pub struct Frame {
    /// When its last byte arrived.
    pub at: Instant,
    pub text: String,
}

impl Frame {
    /// The spinner glyphs in the frame, in order.
    pub fn spinners(&self) -> String {
        self.text.chars().filter(|c| SPINNER.contains(*c)).collect()
    }
}

/// The first position of `needle` in `hay` at or after `from`.
pub fn find(hay: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    if needle.is_empty() || from > hay.len() {
        return None;
    }
    hay[from..]
        .windows(needle.len())
        .position(|w| w == needle)
        .map(|i| i + from)
}

/// Bytes with escapes and control characters made visible.
pub fn visible(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes)
        .chars()
        .map(|c| match c {
            '\x1b' => "\\e".to_string(),
            '\x07' => "\\a".to_string(),
            '\r' => "\\r".to_string(),
            '\n' => "\\n\n".to_string(),
            c if c.is_control() => format!("\\x{:02x}", c as u32),
            c => c.to_string(),
        })
        .collect()
}

/// A process as `ps` lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Proc {
    pub pid: i32,
    pub ppid: i32,
    pub pgid: i32,
    pub command: String,
}

/// Every process on the machine.
pub fn processes() -> Vec<Proc> {
    let out = Command::new("ps")
        .args(["-A", "-o", "pid=,ppid=,pgid=,command="])
        .output()
        .expect("ps");
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|line| {
            let mut parts = line.split_whitespace();
            let pid = parts.next()?.parse().ok()?;
            let ppid = parts.next()?.parse().ok()?;
            let pgid = parts.next()?.parse().ok()?;
            Some(Proc {
                pid,
                ppid,
                pgid,
                command: parts.collect::<Vec<_>>().join(" "),
            })
        })
        .collect()
}

/// The processes below `pid`: its children, their children, and so on.
pub fn descendants(pid: i32) -> Vec<Proc> {
    let all = processes();
    let mut found: Vec<Proc> = Vec::new();
    let mut parents = vec![pid];
    while let Some(parent) = parents.pop() {
        for p in all.iter().filter(|p| p.ppid == parent) {
            if !found.iter().any(|f| f.pid == p.pid) {
                found.push(p.clone());
                parents.push(p.pid);
            }
        }
    }
    found
}

/// Whether no process `pid` exists (a zombie still exists).
pub fn gone(pid: i32) -> bool {
    // SAFETY: signal 0 only checks that the process exists.
    let ret = unsafe { libc::kill(pid, 0) };
    ret == -1 && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH)
}

/// Whether process group `pgid` has no process left.
pub fn group_gone(pgid: i32) -> bool {
    // SAFETY: signal 0 only checks that the group has a process.
    let ret = unsafe { libc::killpg(pgid, 0) };
    ret == -1 && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH)
}

/// Waits up to `limit` for every process of `procs` and every process group
/// they were in to be gone; what is left otherwise (processes, groups).
pub fn left_after(procs: &[Proc], limit: Duration) -> (Vec<Proc>, Vec<i32>) {
    let start = Instant::now();
    loop {
        let alive: Vec<Proc> = procs.iter().filter(|p| !gone(p.pid)).cloned().collect();
        let mut groups: Vec<i32> = procs.iter().map(|p| p.pgid).filter(|g| !group_gone(*g)).collect();
        groups.sort_unstable();
        groups.dedup();
        if (alive.is_empty() && groups.is_empty()) || start.elapsed() > limit {
            return (alive, groups);
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}
