//! Exit codes and the errors that end a command (port of `src/core/errors.ts`).

use std::fmt;

use crate::cli::output::Output;
use crate::cli::usage::USAGE;

/// Exit codes, as documented in contracts/cli.md (FR-004).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(i32)]
pub enum Exit {
    Ok = 0,
    /// Usage or precondition error; also a finished run whose push of a rebased branch was
    /// refused or failed, or whose publish was refused or failed (spec 009).
    Usage = 1,
    /// Stopped at an unresolved merge conflict, or at a rebase conflict in `rebase`.
    Conflict = 2,
    /// Stopped at a step that fails only on the patched tree.
    Step = 3,
    /// The step fails on plain upstream too.
    Upstream = 4,
    /// Harness out of attempts, fix bound reached, or a harness that kept failing to run.
    Harness = 5,
    /// Stopped at a failing acceptance check with no accepted fix.
    Acceptance = 6,
    Hup = 129,
    Int = 130,
    Term = 143,
}

impl Exit {
    /// The numeric process exit code.
    pub fn code(self) -> i32 {
        self as i32
    }
}

/// An error that ends a command.
#[derive(Debug)]
pub enum Error {
    /// A precondition error with lines that explain it, shown below its
    /// message. A card leads with the shorter `headline` when there is one.
    Explained {
        message: String,
        lines: Vec<String>,
        headline: Option<String>,
        exit: Exit,
    },
    /// A command-line usage error: the message plus the usage text.
    Usage(String),
    /// A file or process error.
    Io(std::io::Error),
}

/// `Result` with debaser's [`Error`].
pub type Result<T> = std::result::Result<T, Error>;

impl Error {
    /// A plain error: `debaser: <message>`, exit 1 (TypeScript's `throw Error(…)`).
    pub fn msg(message: impl Into<String>) -> Error {
        Error::explained(message, Vec::new())
    }

    /// A precondition error (exit 1) with explaining lines.
    pub fn explained(message: impl Into<String>, lines: Vec<String>) -> Error {
        Error::Explained {
            message: message.into(),
            lines,
            headline: None,
            exit: Exit::Usage,
        }
    }

    /// Adds the shorter headline a card leads with.
    pub fn with_headline(self, headline: impl Into<String>) -> Error {
        match self {
            Error::Explained {
                message, lines, exit, ..
            } => Error::Explained {
                message,
                lines,
                headline: Some(headline.into()),
                exit,
            },
            other => other,
        }
    }

    /// The exit code this error ends the command with.
    pub fn exit(&self) -> Exit {
        match self {
            Error::Explained { exit, .. } => *exit,
            Error::Usage(_) | Error::Io(_) => Exit::Usage,
        }
    }

    /// The explaining lines (empty for usage and I/O errors).
    pub fn lines(&self) -> &[String] {
        match self {
            Error::Explained { lines, .. } => lines,
            _ => &[],
        }
    }

    /// The headline, when there is one.
    pub fn headline(&self) -> Option<&str> {
        match self {
            Error::Explained { headline, .. } => headline.as_deref(),
            _ => None,
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Explained { message, .. } => f.write_str(message),
            Error::Usage(message) => f.write_str(message),
            Error::Io(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Error {
        Error::Io(e)
    }
}

/// Prints an error as 0.1.2 does (`src/cli/main.ts:105` and `usageError`):
/// `debaser: <message>` and the explaining lines on stderr, or for a usage
/// error the message followed by the usage text.
pub fn report_error(err: &Error, out: &Output) {
    let text = match err {
        Error::Usage(message) => format!("debaser: {message}\n{USAGE}\n"),
        _ => {
            let mut all = vec![format!("debaser: {err}")];
            all.extend(err.lines().iter().cloned());
            all.join("\n") + "\n"
        }
    };
    out.err(text.as_bytes());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exit_codes_have_the_documented_numbers() {
        let all = [
            (Exit::Ok, 0),
            (Exit::Usage, 1),
            (Exit::Conflict, 2),
            (Exit::Step, 3),
            (Exit::Upstream, 4),
            (Exit::Harness, 5),
            (Exit::Acceptance, 6),
            (Exit::Hup, 129),
            (Exit::Int, 130),
            (Exit::Term, 143),
        ];
        for (exit, code) in all {
            assert_eq!(exit.code(), code);
        }
    }

    #[test]
    fn an_explained_error_prints_its_message_and_lines() {
        let (out, buf) = Output::capture();
        let err = Error::explained(
            "another debaser command is running",
            vec!["  wait for it to finish".into()],
        )
        .with_headline("busy");
        report_error(&err, &out);
        assert_eq!(
            buf.lock().unwrap().stderr_text(),
            "debaser: another debaser command is running\n  wait for it to finish\n"
        );
        assert_eq!(err.exit(), Exit::Usage);
        assert_eq!(err.headline(), Some("busy"));
    }

    #[test]
    fn a_usage_error_prints_the_message_then_the_usage_text() {
        let (out, buf) = Output::capture();
        report_error(&Error::Usage("unknown command frob".into()), &out);
        let text = buf.lock().unwrap().stderr_text();
        assert!(text.starts_with("debaser: unknown command frob\nusage: debaser [--dir <path>] <command> [options]\n"));
        assert!(text.ends_with("ended by SIGHUP/SIGINT/SIGTERM.\n"));
    }
}
