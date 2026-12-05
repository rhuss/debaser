//! The writer for standard output and standard error (FR-021).
//!
//! Run logic never prints directly: everything goes through an [`Output`].
//! This is the plain sink of 0.1.2 (`src/cli/main.ts`): progress lines go to
//! stderr as `debaser: <line>\n`, child output is echoed to stderr (decoded
//! as UTF-8 with replacement characters, as 0.1.x did), and outcome lines go
//! to stdout. A live view routes the context's hooks to itself instead
//! (`cli::commands::start_view`); its frames are the only other writes to the
//! terminal (`live::view::stdout_writer`, used by `live/live.rs` and
//! `live/task_view.rs`; `cargo xtask lint` keeps it so).

use std::io::Write;
use std::sync::{Arc, Mutex};

/// Where an [`Output`] writes.
#[derive(Clone)]
enum Target {
    /// The process's stdout and stderr.
    Std,
    /// In-memory buffers, for tests.
    Capture(Arc<Mutex<Captured>>),
}

/// What a capturing [`Output`] collected.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Captured {
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

impl Captured {
    /// The collected stdout as text (lossy UTF-8).
    pub fn stdout_text(&self) -> String {
        String::from_utf8_lossy(&self.stdout).into_owned()
    }
    /// The collected stderr as text (lossy UTF-8).
    pub fn stderr_text(&self) -> String {
        String::from_utf8_lossy(&self.stderr).into_owned()
    }
}

/// The one output sink of a command. A clone writes to the same place.
#[derive(Clone)]
pub struct Output {
    target: Target,
}

impl Output {
    /// An output writing to the process's stdout and stderr.
    pub fn std() -> Output {
        Output { target: Target::Std }
    }

    /// An output collecting into memory, with the handle to read it back.
    pub fn capture() -> (Output, Arc<Mutex<Captured>>) {
        let buf = Arc::new(Mutex::new(Captured::default()));
        (
            Output {
                target: Target::Capture(buf.clone()),
            },
            buf,
        )
    }

    /// Writes `bytes` to stdout.
    pub fn out(&self, bytes: &[u8]) {
        match &self.target {
            Target::Std => {
                let mut s = std::io::stdout().lock();
                let _ = s.write_all(bytes);
                let _ = s.flush();
            }
            Target::Capture(buf) => lock(buf).stdout.extend_from_slice(bytes),
        }
    }

    /// Writes `bytes` to stderr.
    pub fn err(&self, bytes: &[u8]) {
        match &self.target {
            Target::Std => {
                let mut s = std::io::stderr().lock();
                let _ = s.write_all(bytes);
                let _ = s.flush();
            }
            Target::Capture(buf) => lock(buf).stderr.extend_from_slice(bytes),
        }
    }

    /// A progress line: `debaser: <line>\n` on stderr.
    pub fn progress(&self, line: &str) {
        self.err(format!("debaser: {line}\n").as_bytes());
    }

    /// Output of a child process, on stderr. Like 0.1.x (`io.err(new
    /// TextDecoder().decode(chunk))`), each chunk is decoded on its own: bytes
    /// that are not UTF-8 become U+FFFD, a character split across two chunks is
    /// mangled the same way, and a byte order mark at a chunk's start is dropped.
    pub fn echo(&self, bytes: &[u8]) {
        let text = String::from_utf8_lossy(bytes);
        self.err(text.strip_prefix('\u{feff}').unwrap_or(&text).as_bytes());
    }
}

/// Locks a capture buffer, recovering it when a panicking writer poisoned it.
fn lock(buf: &Mutex<Captured>) -> std::sync::MutexGuard<'_, Captured> {
    buf.lock().unwrap_or_else(|e| e.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_goes_to_stderr_with_the_debaser_prefix_and_outcome_lines_to_stdout() {
        let (out, buf) = Output::capture();
        out.progress("fetching upstream");
        out.out(b"done\n");
        out.echo(b"\xffraw");
        let got = buf.lock().unwrap().clone();
        assert_eq!(got.stdout, b"done\n");
        // Child output is decoded as 0.1.x's TextDecoder did: invalid bytes become U+FFFD.
        assert_eq!(got.stderr, "debaser: fetching upstream\n\u{fffd}raw".as_bytes());
        // A fresh TextDecoder per chunk drops a byte order mark at each chunk's start.
        out.echo(b"\xef\xbb\xbfbom \xef\xbb\xbf");
        assert_eq!(
            buf.lock().unwrap().stderr,
            "debaser: fetching upstream\n\u{fffd}rawbom \u{feff}".as_bytes()
        );
    }
}
