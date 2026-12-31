//! The `cargo-test` failure parser (port of `src/plugins/parsers/cargo-test.ts`).

use std::sync::LazyLock;

use regex_lite::Regex;

use super::bun_test::list;
use super::{FailureParser, JS_SPACE, ParsedFailure, js_trim, regex};

/// A failed test's output block (on the trimmed line).
static BLOCK: LazyLock<Regex> = LazyLock::new(|| regex(&format!(r"^---- ([^{JS_SPACE}]+) stdout ----$")));
static PANIC: LazyLock<Regex> = LazyLock::new(|| {
    regex(&format!(
        r"panicked at (?:'[^']*', )?([^{JS_SPACE}:]+\.rs):\d+(?::\d+)?"
    ))
});
/// A compiler diagnostic's location.
static AT: LazyLock<Regex> = LazyLock::new(|| regex(&format!(r"^[{JS_SPACE}]*--> ([^{JS_SPACE}:]+\.rs):\d+(?::\d+)?")));
static COMPILE_ERROR: LazyLock<Regex> = LazyLock::new(|| regex(r"^error(?:\[E\d+\])?: "));
static RESULT: LazyLock<Regex> = LazyLock::new(|| regex(r"test result: FAILED\. (\d+) passed; (\d+) failed"));

/// `cargo test` (and compile errors before it): failed tests from their
/// `---- <name> stdout ----` blocks, files from `panicked at <file>:<line>` and
/// compiler `--> <file>:<line>` locations. No narrowing: cargo filters tests
/// by name, not by file.
pub struct CargoTest;

impl FailureParser for CargoTest {
    fn name(&self) -> &'static str {
        "cargo-test"
    }

    fn parse(&self, log: &str, root: &str) -> ParsedFailure {
        let mut tests: Vec<String> = Vec::new();
        let mut files: Vec<String> = Vec::new();
        let mut add = |file: &str| {
            let path = if file.starts_with('/') && !root.is_empty() {
                node_relative(root, file)
            } else {
                file.to_string()
            };
            // 0.1.2 filters after making the path relative, so a toolchain or
            // registry path outside `root` gets through as `../..`.
            if !files.contains(&path) && !path.starts_with("/rustc/") && !path.contains(".cargo/registry") {
                files.push(path);
            }
        };
        let mut compile_errors = 0;
        for line in log.split('\n') {
            if let Some(block) = BLOCK.captures(js_trim(line))
                && !tests.iter().any(|t| *t == block[1])
            {
                tests.push(block[1].to_string());
            }
            if let Some(panic) = PANIC.captures(line) {
                add(&panic[1]);
            }
            if let Some(at) = AT.captures(line) {
                add(&at[1]);
            }
            if COMPILE_ERROR.is_match(line)
                && !["error: test failed", "error: could not compile", "error: aborting"]
                    .iter()
                    .any(|p| line.starts_with(p))
            {
                compile_errors += 1;
            }
        }
        let result = RESULT.captures(log);
        let summary = if !tests.is_empty() {
            let n = tests.len();
            let (s, verb_s) = if n > 1 { ("s", "") } else { ("", "s") };
            let counts = result
                .map(|r| format!(": {} passed, {} failed", &r[1], &r[2]))
                .unwrap_or_default();
            format!("{n} test{s} fail{verb_s} ({}){counts}", list(&tests, 2))
        } else if compile_errors > 0 {
            let s = if compile_errors > 1 { "s" } else { "" };
            let place = if files.is_empty() {
                String::new()
            } else {
                format!(" in {}", list(&files, 3))
            };
            format!("{compile_errors} compile error{s}{place}")
        } else {
            String::new()
        };
        ParsedFailure {
            implicated_paths: files.clone(),
            failed_files: files,
            failed_tests: tests,
            failures: Vec::new(),
            summary,
            narrowed_args: None,
        }
    }
}

/// Node's `path.relative(from, to)` for an absolute `to`: both resolved (a
/// relative `from` against the working directory, as Node does), then `..`
/// for each segment of `from` past the common part, then the rest of `to`.
fn node_relative(from: &str, to: &str) -> String {
    if from == to {
        return String::new();
    }
    let cwd;
    let from = if from.starts_with('/') {
        from
    } else {
        cwd = std::env::current_dir()
            .map(|d| format!("{}/{from}", d.to_string_lossy()))
            .unwrap_or_else(|_| format!("/{from}"));
        &cwd
    };
    let (from, to) = (segments(from), segments(to));
    let common = from.iter().zip(&to).take_while(|(a, b)| a == b).count();
    let mut parts = vec![".."; from.len() - common];
    parts.extend_from_slice(&to[common..]);
    parts.join("/")
}

/// The segments of an absolute path after Node's `path.resolve`: empty and `.`
/// segments dropped, `..` taking back one (never above the root).
fn segments(path: &str) -> Vec<&str> {
    let mut out = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                out.pop();
            }
            part => out.push(part),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn log() -> String {
        [
            "$ cargo test",
            "   Compiling rtk v0.9.0 (/r)",
            "running 12 tests",
            "test rewrite::podman_ps ... FAILED",
            "test rewrite::docker_ps ... ok",
            "test hooks::read_config ... FAILED",
            "",
            "failures:",
            "",
            "---- rewrite::podman_ps stdout ----",
            "thread 'rewrite::podman_ps' panicked at src/rewrite.rs:120:9:",
            "assertion `left == right` failed",
            "",
            "---- hooks::read_config stdout ----",
            "thread 'hooks::read_config' panicked at /r/src/hooks/config.rs:44:5:",
            "called `Result::unwrap()` on an `Err` value",
            "",
            "failures:",
            "    rewrite::podman_ps",
            "    hooks::read_config",
            "",
            "test result: FAILED. 10 passed; 2 failed; 0 ignored; 0 measured; 0 filtered out",
        ]
        .join("\n")
    }

    #[test]
    fn cargo_test_failures_name_the_failing_tests_and_the_files_they_panicked_in() {
        let parsed = CargoTest.parse(&log(), "/r");
        assert_eq!(parsed.failed_tests, ["rewrite::podman_ps", "hooks::read_config"]);
        assert_eq!(parsed.failed_files, ["src/rewrite.rs", "src/hooks/config.rs"]);
        assert_eq!(parsed.implicated_paths, ["src/rewrite.rs", "src/hooks/config.rs"]);
        assert_eq!(
            parsed.summary,
            "2 tests fail (rewrite::podman_ps, hooks::read_config): 10 passed, 2 failed"
        );
        assert_eq!(parsed.narrowed_args, None);
        assert_eq!(parsed.failures, []);
    }

    #[test]
    fn compile_errors_before_the_tests_name_their_files_from_the_compilers_locations() {
        let parsed = CargoTest.parse(
            &[
                "error[E0425]: cannot find value `x` in this scope",
                "  --> src/main.rs:10:5",
                "error[E0308]: mismatched types",
                "   --> src/rewrite.rs:7:12",
                "error: could not compile `rtk` (bin \"rtk\") due to 2 previous errors",
            ]
            .join("\n"),
            "/r",
        );
        assert_eq!(parsed.failed_tests, Vec::<String>::new());
        assert_eq!(parsed.implicated_paths, ["src/main.rs", "src/rewrite.rs"]);
        assert_eq!(parsed.summary, "2 compile errors in src/main.rs, src/rewrite.rs");
        assert_eq!(CargoTest.parse("everything is fine", "/r").summary, "");
    }

    /// Expected values from 0.1.2 under Bun: paths are made relative the way
    /// Node's `path.relative` does it, and only then filtered.
    #[test]
    fn absolute_paths_are_made_relative_like_node() {
        let parsed = CargoTest.parse(
            &[
                "thread 'a' panicked at /r/src/a.rs:1:2:",
                "thread 'b' panicked at 'boom', /r/sub/../src//b.rs:3:4",
                "thread 'c' panicked at /rustc/abc/library/core/src/x.rs:5:6:",
                "  --> /home/u/.cargo/registry/src/x/lib.rs:1:1",
                "  --> /elsewhere/c.rs:1:1",
                "  --> /r/src/a.rs:9:9",
                "error: aborting due to 1 previous error",
                "error: test failed, to rerun pass `--lib`",
            ]
            .join("\n"),
            "/r/sub/",
        );
        assert_eq!(
            parsed.failed_files,
            [
                "../src/a.rs",
                "../src/b.rs",
                "../../rustc/abc/library/core/src/x.rs",
                "../../elsewhere/c.rs"
            ]
        );
        assert_eq!(parsed.summary, "");
        let same = CargoTest.parse("  --> /r/x.rs:1:1\nerror: x\n", "/r/x.rs");
        assert_eq!(same.failed_files, [""]);
        assert_eq!(same.summary, "1 compile error in ");
        assert_eq!(node_relative("/", "/foo/b.rs"), "foo/b.rs");
        assert_eq!(node_relative("/r/a/b", "/r/x.rs"), "../../x.rs");
        assert_eq!(node_relative("/r/", "/r/../../x.rs"), "../x.rs");
    }
}
