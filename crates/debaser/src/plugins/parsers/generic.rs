//! The `generic` failure parser and its log scan (port of
//! `src/plugins/parsers/generic.ts`).

use std::collections::HashSet;
use std::sync::LazyLock;

use regex_lite::Regex;

use super::{FailureParser, JS_SPACE, ParsedFailure, regex};

/// A line that holds nothing but a path (with an optional colon).
static PATH_ONLY: LazyLock<Regex> =
    LazyLock::new(|| regex(&format!(r"^[{JS_SPACE}]*[^{JS_SPACE}:()]+:?[{JS_SPACE}]*$")));

/// A path-like word. 0.1.2's pattern is
/// ``/(?:^|[\s"'`(\[])(PATH)(?=[:\s"'`()\],]|$)/gm``; `regex-lite` has no
/// lookahead, so the last group consumes its character and [`named_paths`]
/// resumes the scan at the end of the path, where JavaScript's `lastIndex`
/// stands. The multi-line `^` and `$` become text boundaries: every
/// JavaScript line terminator is in the two classes already.
static PATH: LazyLock<Regex> = LazyLock::new(|| {
    regex(&format!(
        r#"(?:^|[{JS_SPACE}"'`(\[])((?:\.{{0,2}}/)?[\w@.-]+(?:/[\w@.-]+)*\.[A-Za-z0-9]+)(?:[:{JS_SPACE}"'`()\],]|$)"#
    ))
});
/// A version number, which looks like a path to [`PATH`].
static VERSION: LazyLock<Regex> = LazyLock::new(|| regex(r"^\d+(?:\.\d+)*$"));

/// The failing output without the commands debaser logged and without lines
/// that hold nothing but a path, such as the file headers a test runner prints
/// for every file it runs, so only files the failure itself names remain.
pub fn failure_text(log: &str) -> String {
    log.split('\n')
        .filter(|line| !line.starts_with("$ ") && !PATH_ONLY.is_match(line))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Path-like words a failure names (outside lines that hold nothing but a
/// path), relative to `root` when under it, without repeats in first-seen order.
/// 0.1.2's `root` defaults to `""`.
pub fn named_paths(log: &str, root: &str) -> Vec<String> {
    let text = failure_text(log);
    let prefix = if root.is_empty() {
        String::new()
    } else {
        format!("{}/", root.strip_suffix('/').unwrap_or(root))
    };
    let mut seen = HashSet::new();
    let mut found = Vec::new();
    let mut at = 0;
    while let Some(caps) = PATH.captures_at(&text, at) {
        let m = caps.get(1).expect("the path group takes part in every match");
        at = m.end();
        let mut path = m.as_str();
        path = path.strip_prefix("./").unwrap_or(path);
        if !prefix.is_empty()
            && let Some(rest) = path.strip_prefix(prefix.as_str())
        {
            path = rest;
        }
        if !VERSION.is_match(path) && seen.insert(path) {
            found.push(path.to_string());
        }
    }
    found
}

/// A step without a parser of its own: the generic log scan for implicated paths.
pub struct Generic;

impl FailureParser for Generic {
    fn name(&self) -> &'static str {
        "generic"
    }

    fn parse(&self, log: &str, root: &str) -> ParsedFailure {
        ParsedFailure {
            implicated_paths: named_paths(log, root),
            ..ParsedFailure::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failure_log_names_a_file_only_outside_lines_that_hold_nothing_but_a_path() {
        let log = [
            "$ sh -c test -f src/e.ts",
            "src/a.test.ts:",
            "(pass) works",
            "  src/b.test.ts",
            "src/c.ts(3,4): error",
            "at x (/r/src/d.ts:1:2)",
        ]
        .join("\n");
        let text = failure_text(&log);
        assert_eq!(
            ["src/a.test.ts", "src/b.test.ts", "src/c.ts", "src/d.ts", "src/e.ts"].map(|f| text.contains(f)),
            [false, false, true, true, false]
        );
        assert!(named_paths(&log, "").contains(&"src/c.ts".to_string()));
        assert!(!named_paths(&log, "").contains(&"src/a.test.ts".to_string()));
        let parsed = Generic.parse(&log, "/r");
        assert_eq!(parsed.summary, "");
        assert_eq!(parsed.narrowed_args, None);
        assert_eq!(parsed.failures, []);
    }

    /// Expected values from 0.1.2 under Bun.
    #[test]
    fn the_scan_resumes_after_each_path_as_javascript_does() {
        // A path's closing space opens the next one; a comma closes but doesn't open.
        assert_eq!(
            named_paths("a.ts b.ts,c.ts (d.ts)(e.ts)", ""),
            ["a.ts", "b.ts", "d.ts", "e.ts"]
        );
        assert_eq!(named_paths("x\u{A0}src/a.ts\u{A0}y", ""), ["src/a.ts"]);
        assert_eq!(
            failure_text("x\u{A0}src/a.ts\u{A0}y"),
            "x\u{A0}src/a.ts\u{A0}y",
            "a no-break space separates words"
        );
        assert_eq!(
            named_paths("src/a.ts:1:2 error\r\n  at b.ts\r\nfail c.ts\r", ""),
            ["src/a.ts", "b.ts", "c.ts"]
        );
        assert_eq!(
            named_paths("fail src/a.ts\u{2028}src/b.ts x", ""),
            ["src/a.ts", "src/b.ts"]
        );
        assert_eq!(
            named_paths(
                "see ./src/x.ts and /r/src/y.ts and 1.2.3 and v1.2 and ../up/z.ts",
                "/r/"
            ),
            ["src/x.ts", "src/y.ts", "v1.2", "../up/z.ts"]
        );
        assert_eq!(named_paths("see /abs/q.ts", "/"), ["abs/q.ts"]);
    }
}
