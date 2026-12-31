//! The `tsc` failure parser (port of `src/plugins/parsers/tsc.ts`).

use std::sync::LazyLock;

use regex_lite::Regex;

use super::bun_test::list;
use super::{FailureParser, JS_SPACE, ParsedFailure, regex, unique};

/// A type error's location; the lazy file part stops at the first `(l,c)`
/// that is followed by `: error TS`.
static ERROR: LazyLock<Regex> = LazyLock::new(|| regex(&format!(r"^([^{JS_SPACE}]+?)\(\d+,\d+\): error TS\d+")));

/// `tsc`: the files with type errors (`path(line,col): error TSnnnn`).
pub struct Tsc;

impl FailureParser for Tsc {
    fn name(&self) -> &'static str {
        "tsc"
    }

    fn parse(&self, log: &str, _root: &str) -> ParsedFailure {
        let errors: Vec<&str> = log
            .split('\n')
            .filter_map(|line| ERROR.captures(line)?.get(1).map(|m| m.as_str()))
            .collect();
        let files = unique(errors.iter().copied());
        let summary = if errors.is_empty() {
            String::new()
        } else {
            let s = if errors.len() > 1 { "s" } else { "" };
            format!("{} type error{s} in {}", errors.len(), list(&files, 3))
        };
        ParsedFailure {
            failed_files: files.clone(),
            failed_tests: Vec::new(),
            failures: Vec::new(),
            implicated_paths: files,
            summary,
            narrowed_args: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tsc_failures_name_the_files_with_type_errors() {
        let parsed = Tsc.parse(
            "src/voice/main.ts(187,55): error TS2353: x\nsrc/voice/tuning.ts(54,5): error TS2741: y\nsrc/voice/tuning.ts(97,5): error TS7053: z\n",
            "/r",
        );
        assert_eq!(
            parsed.summary,
            "3 type errors in src/voice/main.ts, src/voice/tuning.ts"
        );
        assert_eq!(parsed.failed_files, ["src/voice/main.ts", "src/voice/tuning.ts"]);
        assert_eq!(parsed.implicated_paths, ["src/voice/main.ts", "src/voice/tuning.ts"]);
        assert_eq!(parsed.narrowed_args, None);
        assert_eq!(parsed.failures, []);
        assert_eq!(Tsc.parse("error: lockfile had changes", "/r").summary, "");
    }

    /// Expected values from 0.1.2 under Bun.
    #[test]
    fn the_lazy_file_part_keeps_parentheses_in_names() {
        let parsed = Tsc.parse(
            "src/a(1,2).ts(3,4): error TS1: x\nsrc/b.ts(1,1): error TS2: y\nsrc/c.ts(1,1): error TS2: y\nsrc/d.ts(1,1): error TS2: y\n",
            "/r",
        );
        assert_eq!(
            parsed.failed_files,
            ["src/a(1,2).ts", "src/b.ts", "src/c.ts", "src/d.ts"]
        );
        assert_eq!(
            parsed.summary,
            "4 type errors in src/a(1,2).ts, src/b.ts, src/c.ts, +1 more"
        );
    }
}
