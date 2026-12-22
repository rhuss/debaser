//! Failure parsers: what a failing step's log says (port of
//! `src/plugins/parsers/`, contracts/plugins.md).
//!
//! The patterns are 0.1.2's JavaScript regexes translated to `regex-lite`. Two
//! differences need care everywhere: JavaScript's `\s` (and `trim()`) covers
//! Unicode spaces where `regex-lite`'s `\s` is ASCII only, so the patterns use
//! [`JS_SPACE`] instead; and a multi-line `^`/`$` in JavaScript also breaks
//! lines at `\r`, U+2028 and U+2029, which [`js_lines`] reproduces.

use std::collections::HashSet;

use regex_lite::Regex;

pub mod bun_test;
pub mod cargo_test;
pub mod generic;
pub mod registry;
pub mod tsc;

/// A test that failed, by the file it ran in (when the log says) and its name:
/// the same name can occur in several files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FailedTest {
    pub file: Option<String>,
    pub name: String,
}

/// What a failure parser reads from a failing step's log (contracts/plugins.md).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ParsedFailure {
    /// Repo-relative files that failed (test files, files with type errors).
    pub failed_files: Vec<String>,
    /// The names of the tests that failed.
    pub failed_tests: Vec<String>,
    /// The same tests with their files, timeouts included; empty for a parser
    /// whose tests cannot be told apart by file.
    pub failures: Vec<FailedTest>,
    /// Paths the failure points at, for attribution (FR-027).
    pub implicated_paths: Vec<String>,
    /// One line for stops and reports; "" when the log says nothing parseable.
    pub summary: String,
    /// The value of `{tests}` for the flaky rerun; `None` reruns in full.
    pub narrowed_args: Option<Vec<String>>,
}

/// Reads a failing step's log; a recipe step names one by `parser`.
pub trait FailureParser: Send + Sync {
    /// The name a recipe step uses to pick this parser.
    fn name(&self) -> &'static str;
    /// What the log of a failed step says; `root` is the checkout it ran in.
    fn parse(&self, log: &str, root: &str) -> ParsedFailure;
}

/// The body of a regex class for JavaScript's `\s`: its WhiteSpace and
/// LineTerminator characters (`[{JS_SPACE}]`, negated `[^{JS_SPACE}]`).
pub(crate) const JS_SPACE: &str =
    r"\t\n\x0B\x0C\r \xA0\x{1680}\x{2000}-\x{200A}\x{2028}\x{2029}\x{202F}\x{205F}\x{3000}\x{FEFF}";

/// JavaScript's `trim()`, which removes the characters of [`JS_SPACE`].
pub(crate) use crate::core::text::js_trim;

/// The lines a multi-line JavaScript regex sees: `^` and `$` match at every
/// `\n`, `\r`, U+2028 and U+2029, so `\r\n` holds an empty line.
pub(crate) fn js_lines(s: &str) -> impl Iterator<Item = &str> {
    s.split(['\n', '\r', '\u{2028}', '\u{2029}'])
}

/// Compiles one of the parsers' fixed patterns.
pub(crate) fn regex(pattern: &str) -> Regex {
    Regex::new(pattern).unwrap_or_else(|e| panic!("bad parser pattern {pattern:?}: {e}"))
}

/// The items without repeats, in first-seen order (JavaScript's `[...new Set(items)]`).
pub(crate) fn unique<'a>(items: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    let mut seen = HashSet::new();
    items
        .into_iter()
        .filter(|item| seen.insert(*item))
        .map(str::to_string)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn javascript_whitespace_and_line_breaks_are_kept() {
        assert_eq!(js_trim("\u{FEFF}\u{A0} x \u{3000}\r"), "x");
        assert_eq!(js_trim("\u{85}x"), "\u{85}x", "NEL is no JavaScript space");
        assert_eq!(js_lines("a\r\nb\u{2028}c").collect::<Vec<_>>(), ["a", "", "b", "c"]);
        // The class and the function agree on every BMP character (all
        // JavaScript spaces are there).
        let class = regex(&format!("^[{JS_SPACE}]$"));
        for c in (0..=0xFFFFu32).filter_map(char::from_u32) {
            assert_eq!(class.is_match(&c.to_string()), crate::core::text::js_space(c), "{c:?}");
        }
        assert_eq!(unique(["b", "a", "b"]), ["b", "a"]);
    }
}
