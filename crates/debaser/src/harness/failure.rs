//! Why a harness call did not produce a usable result, in words a user can act
//! on (spec 007, research R3 and R4): not logged in, a command it needs was
//! not found, timed out, or unrecognized; and the commands that fix it.

use std::path::Path;

use crate::core::text::js_trim;
use crate::harness::verify::{EXITED, HARNESS_DOWN, TIMED_OUT};
use crate::run::stop_view::Command;

/// What went wrong with a harness call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FailureKind {
    NotLoggedIn,
    CommandNotFound,
    /// debaser's timeout, `seconds` as the verdict printed it.
    TimedOut {
        seconds: String,
    },
    Unrecognized,
}

/// A harness failure: its kind, the exit code, and the harness's last line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HarnessFailure {
    pub kind: FailureKind,
    pub code: Option<i32>,
    /// The last non-empty line the harness printed (or its stream's failure).
    pub quote: Option<String>,
}

/// What the harness says when it has no valid login, lowercase (FR-002). The
/// list can grow without a spec change.
const LOGIN: [&str; 6] = [
    "not logged in",
    "run /login",
    "invalid api key",
    "oauth session expired",
    "failed to authenticate",
    "unauthorized",
];

/// Words that make a 401 an HTTP status rather than, say, a line number.
const HTTP: [&str; 4] = ["http", "status", "api error", "error: 401"];

/// Whether `text` holds the HTTP status 401: a number of its own, next to
/// words that say it is one.
fn has_401(text: &str) -> bool {
    let bytes = text.as_bytes();
    let part = |b: Option<u8>| b.is_some_and(|b| b.is_ascii_alphanumeric() || b == b'(' || b == b',');
    let alone = text.match_indices("401").any(|(at, _)| {
        let before = at.checked_sub(1).map(|i| bytes[i]);
        !part(before) && !part(bytes.get(at + 3).copied())
    });
    alone && HTTP.iter().any(|w| text.contains(w))
}

/// Classifies a call that failed (R3): the matching order is login, command
/// not found, timeout. Only the call's own last line and stream failure are
/// looked at, never step logs.
pub fn classify(code: Option<i32>, tail: &str, failed: Option<&str>, timed_out: Option<&str>) -> HarnessFailure {
    let tail = js_trim(tail);
    let failed = failed.map(js_trim).filter(|f| !f.is_empty());
    let text = format!("{tail}\n{}", failed.unwrap_or("")).to_lowercase();
    let quote = if !tail.is_empty() {
        Some(tail.to_string())
    } else {
        failed.map(String::from)
    };
    let non_zero = code.is_some_and(|c| c != 0);
    let kind = if LOGIN.iter().any(|p| text.contains(p)) || has_401(&text) {
        FailureKind::NotLoggedIn
    } else if code == Some(127)
        || (non_zero && (text.contains("command not found") || text.contains("no such file or directory")))
    {
        FailureKind::CommandNotFound
    } else if let Some(seconds) = timed_out {
        FailureKind::TimedOut {
            seconds: seconds.to_string(),
        }
    } else {
        FailureKind::Unrecognized
    };
    HarnessFailure { kind, code, quote }
}

/// Classifies a try from its recorded reason, as `harness::verify::judge`
/// words it: `it timed out after 900s`, `it exited 1: <tail>`, `it exited 1`,
/// or the stream's failure.
pub fn from_reason(reason: &str) -> HarnessFailure {
    let reason = reason.strip_prefix(HARNESS_DOWN).unwrap_or(reason);
    if let Some(seconds) = reason.strip_prefix(TIMED_OUT).and_then(|r| r.strip_suffix('s')) {
        return classify(None, "", None, Some(seconds));
    }
    if let Some(rest) = reason.strip_prefix(EXITED) {
        let (code, tail) = rest.split_once(": ").unwrap_or((rest, ""));
        if let Ok(code) = code.parse::<i32>() {
            return classify(Some(code), tail, None, None);
        }
    }
    classify(None, "", Some(reason), None)
}

impl HarnessFailure {
    /// The short name the card's try rows show (FR-006).
    pub fn short(&self) -> &'static str {
        match self.kind {
            FailureKind::NotLoggedIn => "not logged in",
            FailureKind::CommandNotFound => "command not found",
            FailureKind::TimedOut { .. } => "timed out",
            FailureKind::Unrecognized => "failed",
        }
    }

    /// The cause line's words (contracts/stop-layout.md "Cause lines"); `cmd` is
    /// the configured harness command's first word.
    pub fn cause(&self, cmd: &str) -> String {
        match &self.kind {
            FailureKind::NotLoggedIn => format!("{cmd} is not logged in"),
            FailureKind::CommandNotFound => format!("{cmd} could not find a command it needs"),
            FailureKind::TimedOut { seconds } => {
                format!("the harness timed out after {seconds}s in every attempt")
            }
            FailureKind::Unrecognized => match (self.code, &self.quote) {
                (Some(code), Some(_)) => format!("the harness exited {code}"),
                (Some(code), None) => format!("the harness exited {code} and printed nothing"),
                (None, _) => "the harness failed".to_string(),
            },
        }
    }

    /// Whether a recorded try reason is debaser's timeout.
    pub fn is_timeout(reason: &str) -> bool {
        matches!(from_reason(reason).kind, FailureKind::TimedOut { .. })
    }

    /// The quote, when the cause line shows one.
    pub fn quote(&self) -> Option<&str> {
        match self.kind {
            FailureKind::TimedOut { .. } => None,
            _ => self.quote.as_deref(),
        }
    }

    /// The quote whole: the verdict cuts the last line to 200 units, the
    /// harness log at `log` has it in full (spec edge case: never cut).
    /// The whole line is classified again, so a login error past the cut counts.
    pub fn with_full_quote(self, log: &Path) -> HarnessFailure {
        if let Some(cut) = self.quote.as_deref().and_then(|q| q.strip_suffix('…'))
            && let Some(full) = last_logged_line(log).filter(|l| l.starts_with(cut))
            && !matches!(self.kind, FailureKind::TimedOut { .. })
        {
            return classify(self.code, &full, None, None);
        }
        self
    }
}

/// The last non-empty line a harness printed, from its log: after the command
/// line it starts with, before the `(exit N)` line debaser closes it with.
fn last_logged_line(log: &Path) -> Option<String> {
    let bytes = std::fs::read(log).ok()?;
    let text = String::from_utf8_lossy(&bytes);
    let closing = |l: &str| (l.starts_with("(exit ") || l.starts_with("(killed after ")) && l.ends_with(')');
    let body = text.split_once('\n').map_or("", |(_, rest)| rest);
    let mut lines = body.rsplit('\n').map(js_trim).filter(|l| !l.is_empty()).peekable();
    if lines.peek().is_some_and(|l| closing(l)) {
        lines.next();
    }
    lines.next().map(String::from)
}

/// The commands that fix a harness failure (R4), ending with `debaser
/// continue`. `program` is the harness program as a shell word, `kind` the
/// harness kind, `list` the patch list file and `rerun` the ready-to-run
/// harness call (none when debaser can't name its prompt).
pub fn fix_commands(
    failure: &HarnessFailure,
    kind: &str,
    program: &str,
    list: &str,
    rerun: Option<&str>,
) -> Vec<Command> {
    let by_hand = |why: &str| rerun.map(|r| Command::why(r, why)).into_iter().collect::<Vec<_>>();
    let mut out = match &failure.kind {
        FailureKind::NotLoggedIn if kind == "claude" => vec![
            Command::why(format!("{program} auth status"), "check the login in this terminal"),
            Command::why(program, "then /login, if it is not logged in"),
        ],
        FailureKind::NotLoggedIn => by_hand("run it by hand and log in there"),
        FailureKind::CommandNotFound => by_hand("run it by hand to see what is missing"),
        FailureKind::TimedOut { .. } => vec![Command::why(
            format!("harness.timeout_seconds in {list}"),
            "raise the time limit",
        )],
        FailureKind::Unrecognized => by_hand("run it by hand to see the whole output"),
    };
    out.push(Command::resume(Some("ask the harness again")));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kind(code: Option<i32>, tail: &str) -> FailureKind {
        classify(code, tail, None, None).kind
    }

    #[test]
    fn login_errors_are_recognized_whatever_their_case() {
        for tail in [
            "Not logged in · Please run /login",
            "please run /LOGIN",
            "Error: Invalid API key",
            "OAuth session expired",
            "Failed to authenticate: OAuth session expired",
            "API Error: 401 {\"type\":\"error\"}",
            "HTTP 401",
            "HTTP 401.",
            "request failed with status 401",
            "Unauthorized",
            "request was UNAUTHORIZED",
        ] {
            assert_eq!(kind(Some(1), tail), FailureKind::NotLoggedIn, "{tail}");
        }
        // Numbers and paths that only look like a login error.
        for tail in [
            "took 14012ms",
            "port 4010",
            "401",
            "src/a.ts(401,5): error TS2304",
            // HTTP words, but the 401 is part of something else.
            "HTTP client at src/a.ts(401,5)",
            "status: retried 4010 times",
            "http,401,",
            "open '/app/src/login.ts'",
        ] {
            assert_ne!(kind(Some(1), tail), FailureKind::NotLoggedIn, "{tail}");
        }
    }

    #[test]
    fn a_missing_program_is_exit_127_or_its_message_with_a_failing_exit() {
        assert_eq!(kind(Some(127), "whatever"), FailureKind::CommandNotFound);
        assert_eq!(kind(Some(127), ""), FailureKind::CommandNotFound);
        assert_eq!(
            kind(Some(1), "sh: node: command not found"),
            FailureKind::CommandNotFound
        );
        assert_eq!(
            kind(Some(2), "env: node: No such file or directory"),
            FailureKind::CommandNotFound
        );
        assert_eq!(kind(Some(0), "command not found"), FailureKind::Unrecognized);
    }

    #[test]
    fn debasers_timeout_is_recognized() {
        let f = from_reason("it timed out after 900s");
        assert_eq!(f.kind, FailureKind::TimedOut { seconds: "900".into() });
        assert_eq!(f.quote(), None);
        assert_eq!(f.cause("claude"), "the harness timed out after 900s in every attempt");
        assert_eq!(from_reason("it timed out after 0.5s").short(), "timed out");
    }

    #[test]
    fn the_first_match_wins_login_then_command_then_timeout() {
        let f = classify(Some(127), "Not logged in: command not found", None, Some("9"));
        assert_eq!(f.kind, FailureKind::NotLoggedIn);
        let f = classify(Some(127), "command not found", None, Some("9"));
        assert_eq!(f.kind, FailureKind::CommandNotFound);
        assert_eq!(
            classify(None, "", None, Some("9")).kind,
            FailureKind::TimedOut { seconds: "9".into() }
        );
    }

    #[test]
    fn an_empty_tail_says_the_harness_printed_nothing() {
        let f = from_reason("it exited 3");
        assert_eq!(f.kind, FailureKind::Unrecognized);
        assert_eq!(f.code, Some(3));
        assert_eq!(f.quote(), None);
        assert_eq!(f.cause("claude"), "the harness exited 3 and printed nothing");
        assert_eq!(f.short(), "failed");
        let f = from_reason("it exited 3: segfault at 0x0");
        assert_eq!(f.cause("claude"), "the harness exited 3");
        assert_eq!(f.quote(), Some("segfault at 0x0"));
    }

    #[test]
    fn a_stream_failure_is_the_text_that_is_matched_and_quoted() {
        let f = classify(Some(0), "", Some("authentication_failed: Invalid API key"), None);
        assert_eq!(f.kind, FailureKind::NotLoggedIn);
        assert_eq!(f.quote(), Some("authentication_failed: Invalid API key"));
        let f = from_reason("the model is overloaded");
        assert_eq!(f.kind, FailureKind::Unrecognized);
        assert_eq!(f.quote(), Some("the model is overloaded"));
        assert_eq!(f.cause("claude"), "the harness failed");
        let f = from_reason("the harness failed to run: it exited 1: Not logged in");
        assert_eq!((f.kind, f.code), (FailureKind::NotLoggedIn, Some(1)));
    }

    #[test]
    fn a_wrapper_command_names_the_cause_and_the_fix() {
        let f = from_reason("it exited 1: Not logged in · Please run /login");
        assert_eq!(f.cause("claude-private"), "claude-private is not logged in");
        assert_eq!(f.quote(), Some("Not logged in · Please run /login"));
        let fix = fix_commands(&f, "claude", "claude-private", "/d/patches.json", Some("cd /b && x"));
        let runs: Vec<&str> = fix.iter().map(|c| c.run.as_str()).collect();
        assert_eq!(
            runs,
            ["claude-private auth status", "claude-private", "debaser continue"]
        );
    }

    #[test]
    fn each_failure_has_its_fix_commands() {
        let by_hand = "cd /b && ./agent < /r/fix-conflict.md";
        let runs = |reason: &str, kind: &str| -> Vec<String> {
            fix_commands(&from_reason(reason), kind, "./agent", "/d/patches.json", Some(by_hand))
                .into_iter()
                .map(|c| c.run)
                .collect()
        };
        // Without a prompt to run it on, only continue is left.
        let fix = fix_commands(&from_reason("it exited 2: boom"), "plain", "a", "/l", None);
        assert_eq!(
            fix.iter().map(|c| c.run.as_str()).collect::<Vec<_>>(),
            ["debaser continue"]
        );
        assert_eq!(
            runs("it exited 1: Not logged in", "plain"),
            [by_hand, "debaser continue"]
        );
        assert_eq!(
            runs("it exited 127: agent: not found", "claude"),
            [by_hand, "debaser continue"]
        );
        assert_eq!(
            runs("it timed out after 900s", "claude"),
            ["harness.timeout_seconds in /d/patches.json", "debaser continue"]
        );
        assert_eq!(runs("it exited 2: boom", "plain"), [by_hand, "debaser continue"]);
    }

    #[test]
    fn a_cut_quote_is_read_whole_from_the_log() {
        let dir = std::env::temp_dir().join(format!("debaser-failure-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let log = dir.join("01-check.log");
        let long = "y".repeat(300);
        std::fs::write(&log, format!("$ agent\nfirst\n{long}\n\n(exit 1)\n")).unwrap();
        let cut = format!("it exited 1: {}…", "y".repeat(199));
        let f = from_reason(&cut).with_full_quote(&log);
        assert_eq!(f.quote(), Some(long.as_str()));
        // A quote that isn't cut stays as it is.
        let f = from_reason("it exited 1: short").with_full_quote(&log);
        assert_eq!(f.quote(), Some("short"));
        // A login error past the cut is recognized once the line is whole.
        let late = format!("{} Not logged in", "z".repeat(250));
        std::fs::write(&log, format!("$ agent\n{late}\n(exit 1)\n")).unwrap();
        let cut = from_reason(&format!("it exited 1: {}…", "z".repeat(199)));
        assert_eq!(cut.kind, FailureKind::Unrecognized);
        let whole = cut.with_full_quote(&log);
        assert_eq!(whole.kind, FailureKind::NotLoggedIn);
        assert_eq!(whole.quote(), Some(late.as_str()));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
