//! The `bun-test` failure parser (port of `src/plugins/parsers/bun-test.ts`).

use std::sync::LazyLock;

use regex_lite::Regex;

use super::generic::named_paths;
use super::{FailedTest, FailureParser, JS_SPACE, ParsedFailure, js_lines, js_trim, regex, unique};

/// A failed test in `bun test` output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TestFailure {
    /// The test file it ran in; `None` when the output doesn't say.
    pub file: Option<String>,
    /// The test's name, without bun's duration.
    pub name: String,
    /// Whether bun stopped it at its timeout.
    pub timed_out: bool,
}

/// bun's closing summary, which repeats the failed tests (on the trimmed line).
static CLOSING: LazyLock<Regex> = LazyLock::new(|| regex(r"^\d+ tests? (?:failed|skipped|todo):?$"));
static RAN: LazyLock<Regex> = LazyLock::new(|| regex(r"^Ran \d+ tests?"));
/// The header bun prints before a test file's results.
static HEADER: LazyLock<Regex> = LazyLock::new(|| regex(&format!(r"^([^{JS_SPACE}]+\.(?:test|spec)\.[cm]?[jt]sx?):$")));
static DURATION: LazyLock<Regex> = LazyLock::new(|| regex(r" \[[\d.]+m?s\]$"));
static TIMED_OUT: LazyLock<Regex> = LazyLock::new(|| regex(&format!(r"^[{JS_SPACE}]*\^ this test timed out")));
/// bun's count of errors outside the tests (JavaScript `/^ \d+ errors?$/m`, per line).
static ERRORS: LazyLock<Regex> = LazyLock::new(|| regex(r"^ \d+ errors?$"));

/// The failed tests in `bun test` output, each with the file it ran in (`None`
/// when the output doesn't say). The summary bun repeats at the end is skipped.
pub fn test_failures(log: &str) -> Vec<TestFailure> {
    let mut out: Vec<TestFailure> = Vec::new();
    let mut file: Option<String> = None;
    for line in log.split('\n') {
        if CLOSING.is_match(js_trim(line)) || RAN.is_match(line) {
            break;
        }
        if let Some(header) = HEADER.captures(line) {
            file = Some(header[1].to_string());
        } else if let Some(rest) = line.strip_prefix("(fail) ") {
            out.push(TestFailure {
                file: file.clone(),
                name: DURATION.replace(rest, "").into_owned(),
                timed_out: false,
            });
        } else if TIMED_OUT.is_match(line)
            && let Some(last) = out.last_mut()
        {
            last.timed_out = true;
        }
    }
    out
}

/// The first `n` items joined with `, `, and `, +<k> more` for the rest.
pub fn list<S: AsRef<str>>(items: &[S], n: usize) -> String {
    let shown: Vec<&str> = items.iter().take(n).map(AsRef::as_ref).collect();
    let mut out = shown.join(", ");
    if items.len() > n {
        out.push_str(&format!(", +{} more", items.len() - n));
    }
    out
}

/// `bun test`: failing tests with their files; the flaky rerun runs only those files.
pub struct BunTest;

impl FailureParser for BunTest {
    fn name(&self) -> &'static str {
        "bun-test"
    }

    fn parse(&self, log: &str, root: &str) -> ParsedFailure {
        let failures = test_failures(log);
        let failed: Vec<&TestFailure> = failures.iter().filter(|f| !f.timed_out).collect();
        let timed_out = failures.len() - failed.len();
        let files = unique(failures.iter().filter_map(|f| f.file.as_deref()));
        let failed_files = unique(failed.iter().filter_map(|f| f.file.as_deref()));
        let place = match failed_files.len() {
            0 => String::new(),
            1 => format!(" in {}", failed_files[0]),
            n => format!(" in {n} files"),
        };
        let mut parts = Vec::new();
        if !failed.is_empty() {
            let n = failed.len();
            let names: Vec<&str> = failed.iter().map(|f| f.name.as_str()).collect();
            let (s, verb_s) = if n > 1 { ("s", "") } else { ("", "s") };
            parts.push(format!("{n} test{s} fail{verb_s}{place} ({})", list(&names, 2)));
        }
        if timed_out > 0 {
            parts.push(format!("{timed_out} timed out"));
        }
        // An error bun reports outside the failing tests, like a file it could not
        // load, names no file to narrow to: rerun everything, or it never runs again.
        let unhandled = log.contains("# Unhandled error") || js_lines(log).any(|l| ERRORS.is_match(l));
        let narrowable = !failures.is_empty()
            && failures
                .iter()
                .all(|f| f.file.as_deref().is_some_and(|f| !f.is_empty()))
            && !unhandled;
        let named = named_paths(log, root);
        ParsedFailure {
            implicated_paths: unique(files.iter().chain(&named).map(String::as_str)),
            failed_tests: failures.iter().map(|f| f.name.clone()).collect(),
            failures: failures
                .iter()
                .map(|f| FailedTest {
                    file: f.file.clone(),
                    name: f.name.clone(),
                })
                .collect(),
            summary: parts.join("; "),
            narrowed_args: narrowable.then(|| files.clone()),
            failed_files: files,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bun_log() -> String {
        [
            "$ bun test src",
            "src/bindings.test.ts:",
            "(pass) a preset loads [0.20ms]",
            "(fail) no preset binds a key twice [0.61ms]",
            "",
            "src/release.test.ts:",
            "(fail) an installed release runs the current release [60001.00ms]",
            "  ^ this test timed out after 60000ms.",
            "src/voice/link.test.ts:",
            "(fail) heartbeats renew the presence > on the watch connection [0.55ms]",
            "",
            "3 tests failed:",
            "(fail) no preset binds a key twice [0.61ms]",
            "(fail) an installed release runs the current release [60001.00ms]",
            "(fail) heartbeats renew the presence > on the watch connection [0.55ms]",
            "",
            " 10 pass",
            " 3 fail",
            "Ran 13 tests across 3 files. [61.00s]",
        ]
        .join("\n")
    }

    fn failure(file: &str, name: &str, timed_out: bool) -> TestFailure {
        TestFailure {
            file: Some(file.into()),
            name: name.into(),
            timed_out,
        }
    }

    #[test]
    fn failed_tests_carry_their_file_and_whether_they_timed_out_buns_closing_summary_is_skipped() {
        assert_eq!(
            test_failures(&bun_log()),
            [
                failure("src/bindings.test.ts", "no preset binds a key twice", false),
                failure(
                    "src/release.test.ts",
                    "an installed release runs the current release",
                    true
                ),
                failure(
                    "src/voice/link.test.ts",
                    "heartbeats renew the presence > on the watch connection",
                    false
                ),
            ]
        );
        assert_eq!(test_failures("$ bun test src\n 5 pass\n"), []);
    }

    #[test]
    fn the_failures_hold_every_failed_test_with_its_file_timeouts_included() {
        let test = |file: Option<&str>, name: &str| FailedTest {
            file: file.map(String::from),
            name: name.into(),
        };
        assert_eq!(
            BunTest.parse(&bun_log(), "/r").failures,
            [
                test(Some("src/bindings.test.ts"), "no preset binds a key twice"),
                test(
                    Some("src/release.test.ts"),
                    "an installed release runs the current release"
                ),
                test(
                    Some("src/voice/link.test.ts"),
                    "heartbeats renew the presence > on the watch connection"
                ),
            ]
        );
        // An error outside the tests does not hide the tests that failed.
        assert_eq!(
            BunTest
                .parse("(fail) loose [1ms]\nsrc/a.test.ts:\n(fail) t [1ms]\n 1 error\n", "/r")
                .failures,
            [test(None, "loose"), test(Some("src/a.test.ts"), "t")]
        );
    }

    #[test]
    fn a_failure_summary_names_the_failing_tests_and_counts_timeouts_apart() {
        assert_eq!(
            BunTest.parse(&bun_log(), "/r").summary,
            "2 tests fail in 2 files (no preset binds a key twice, heartbeats renew the presence > on the watch connection); 1 timed out"
        );
        let log = bun_log();
        let one = log.split("src/release.test.ts:").next().unwrap();
        assert_eq!(
            BunTest.parse(one, "/r").summary,
            "1 test fails in src/bindings.test.ts (no preset binds a key twice)"
        );
        assert_eq!(BunTest.parse("segfault", "/r").summary, "");
    }

    #[test]
    fn a_failed_test_run_is_run_again_on_only_its_failing_files_when_bun_names_them() {
        let parsed = BunTest.parse(&bun_log(), "/r");
        let narrowed = parsed.narrowed_args.clone().unwrap();
        assert_eq!(
            narrowed,
            ["src/bindings.test.ts", "src/release.test.ts", "src/voice/link.test.ts"]
        );
        assert_eq!(parsed.failed_files, narrowed);
        for f in &parsed.failed_files {
            assert!(parsed.implicated_paths.contains(f), "{f}");
        }
        assert_eq!(BunTest.parse("$ bun test src\nsegfault\n", "/r").narrowed_args, None);
        // An error bun reports outside the failing tests is retried with everything.
        let unhandled = [
            "$ bun test src",
            "src/bindings.test.ts:",
            "(fail) no preset binds a key twice [0.61ms]",
            "",
            "src/broken.test.ts:",
            "# Unhandled error between tests",
            "error: Cannot find module './nope.ts' from 'src/broken.test.ts'",
            " 1 pass",
            " 1 fail",
            " 1 error",
        ]
        .join("\n");
        assert_eq!(BunTest.parse(&unhandled, "/r").narrowed_args, None);
        assert_eq!(BunTest.parse("(fail) loose [1ms]\n", "/r").narrowed_args, None);
    }

    /// Expected values from 0.1.2 under Bun: JavaScript's multi-line `$` also
    /// ends a line at `\r` and U+2028, and `trim()` and `\s` cover Unicode spaces.
    #[test]
    fn line_breaks_and_spaces_follow_javascript() {
        let narrowed = |log: &str| BunTest.parse(log, "/r").narrowed_args;
        assert_eq!(narrowed("src/a.test.ts:\n(fail) t [1ms]\n 1 error\r\n"), None);
        assert_eq!(narrowed("src/a.test.ts:\n(fail) t [1ms]\n 2 errors\u{2028}"), None);
        assert_eq!(
            narrowed("src/a.test.ts:\n(fail) t [1ms]\n 1 errors here\n"),
            Some(vec!["src/a.test.ts".to_string()])
        );
        assert_eq!(
            test_failures(
                "src/a.test.ts:\n(fail) t [1.5s]\n\u{A0}\u{A0}^ this test timed out\n\u{FEFF}2 tests failed:\u{A0}\n(fail) u\n"
            ),
            [failure("src/a.test.ts", "t", true)]
        );
        let parsed = BunTest.parse("src/a.test.ts:\n(fail) t [1ms] x\n(fail) u [2.5s]\r\n", "/r");
        assert_eq!(parsed.failed_tests, ["t [1ms] x", "u [2.5s]\r"]);
        assert_eq!(parsed.implicated_paths, ["src/a.test.ts", "2.5s"]);
    }
}
