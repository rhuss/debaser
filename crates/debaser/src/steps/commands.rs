//! Step commands (port of `src/steps/commands.ts`): the shell quoting that
//! messages use, and the placeholders a step's command gets filled with.
//!
//! Format v2 renamed 0.1.2's `{output}` to `{artifact}` (research.md R10,
//! contracts/recipe-v2.md); `{root}` and `{tests}` are unchanged.

use std::path::{Component, Path};

use crate::recipes::format::Step;

/// What a step's placeholders stand for in the tree it runs in. `tests` holds
/// the failing test files of a narrowed rerun; `None` on a full run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Vars {
    /// The absolute artifact path, for `{artifact}`.
    pub artifact: String,
    /// The tree the step runs in, for `{root}`.
    pub root: String,
    pub tests: Option<Vec<String>>,
}

/// The test files a run of `step` can be limited to, of those a failing log
/// names; `None` runs the full step. The log is a merged patch's output, so a
/// name counts only when it cannot be read as an option and is a relative path
/// inside the tree, and one that does not leaves nothing to narrow to.
pub fn narrowed(step: &Step, files: Vec<String>) -> Option<Vec<String>> {
    let takes_tests = step.run.iter().any(|arg| arg == "{tests}");
    (takes_tests && !files.is_empty() && files.iter().all(|f| is_path_in_tree(f))).then_some(files)
}

fn is_path_in_tree(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('-')
        && Path::new(name)
            .components()
            .all(|part| matches!(part, Component::Normal(_) | Component::CurDir))
}

/// `text` as one shell word: bare when it is only letters, digits and
/// `_./@+:=,-`, else in single quotes.
pub fn word(text: &str) -> String {
    let bare = !text.is_empty()
        && text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "_./@+:=,-".contains(c));
    if bare {
        text.to_string()
    } else {
        format!("'{}'", text.replace('\'', "'\\''"))
    }
}

/// One argument of a step's command with `{tests}` filled by the rule every
/// filler of the placeholder uses ([`expand`] for a run, the trust question's
/// listing in `crate::recipes::trust`): a whole `{tests}` argument becomes one
/// argument per file of `tests` (none, so all tests run, when a step names no
/// scope), and inside a longer argument the files join as shell words.
pub fn expand_tests(arg: &str, tests: &[String]) -> Vec<String> {
    if arg == "{tests}" {
        return tests.to_vec();
    }
    let words = tests.iter().map(|t| word(t)).collect::<Vec<_>>().join(" ");
    vec![arg.replace("{tests}", &words)]
}

/// A command with `{artifact}`, `{root}` and `{tests}` filled. `{tests}` as a
/// whole argument becomes one argument per file, and on a full run the step's
/// `full_run` scope (nothing, so all tests, when the step names none); inside
/// a longer argument it becomes shell words, by the rule [`expand_tests`]
/// holds, so the command the trust question shows is the command a run
/// executes.
pub fn expand(run: &[String], vars: &Vars, full_run: Option<&[String]>) -> Vec<String> {
    let tests: &[String] = vars.tests.as_deref().unwrap_or(full_run.unwrap_or(&[]));
    let mut out = Vec::new();
    for arg in run {
        if arg == "{tests}" {
            // The scope's files are arguments already; the run's own
            // placeholders never apply to them.
            out.extend(tests.iter().cloned());
        } else {
            let filled = arg.replace("{artifact}", &vars.artifact).replace("{root}", &vars.root);
            out.extend(expand_tests(&filled, tests));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(args: &[&str]) -> Vec<String> {
        args.iter().map(|s| s.to_string()).collect()
    }

    fn vars(tests: Option<&[&str]>) -> Vars {
        Vars {
            artifact: "/t/out/build".into(),
            root: "/t".into(),
            tests: tests.map(v),
        }
    }

    #[test]
    fn a_word_is_quoted_only_when_the_shell_needs_it() {
        assert_eq!(word("/a/b-c_d.e@f+g:h=i,j"), "/a/b-c_d.e@f+g:h=i,j");
        assert_eq!(word("my dir"), "'my dir'");
        assert_eq!(word("it's"), "'it'\\''s'");
        assert_eq!(word(""), "''");
        assert_eq!(word("é"), "'é'");
    }

    #[test]
    fn a_step_narrows_to_relative_paths_inside_the_tree_only() {
        let step = crate::steps::isolated::tests::step;
        let takes_tests = Step {
            run: v(&["bun", "test", "{tests}"]),
            ..step("test", "")
        };
        for ok in [
            v(&["a.test.ts"]),
            v(&["src/b-c.test.ts", "./d.test.ts", "a..b/e.test.ts"]),
        ] {
            assert_eq!(narrowed(&takes_tests, ok.clone()), Some(ok));
        }
        for bad in [
            "",
            "-t",
            "--preload=/x.test.ts",
            "/x.test.ts",
            "../x.test.ts",
            "src/../../x.test.ts",
        ] {
            assert_eq!(narrowed(&takes_tests, v(&["a.test.ts", bad])), None, "{bad}");
        }
        assert_eq!(narrowed(&takes_tests, Vec::new()), None);
        assert_eq!(narrowed(&step("test", "bun test {tests}"), v(&["a.test.ts"])), None);
    }

    #[test]
    fn placeholders_fill_the_output_the_root_and_the_tests_to_rerun() {
        assert_eq!(
            expand(&v(&["bun", "build.ts", "--outfile", "{artifact}"]), &vars(None), None),
            v(&["bun", "build.ts", "--outfile", "/t/out/build"])
        );
        assert_eq!(
            expand(&v(&["bun", "test", "{tests}"]), &vars(None), None),
            v(&["bun", "test"])
        );
        assert_eq!(
            expand(
                &v(&["bun", "test", "{tests}"]),
                &vars(Some(&["a.test.ts", "b c.test.ts"])),
                None
            ),
            v(&["bun", "test", "a.test.ts", "b c.test.ts"])
        );
        assert_eq!(
            expand(
                &v(&["sh", "-c", "cd {root} && bun test {tests}"]),
                &vars(Some(&["b c.test.ts"])),
                None
            ),
            v(&["sh", "-c", "cd /t && bun test 'b c.test.ts'"])
        );
    }

    #[test]
    fn a_steps_full_run_scope_fills_tests_on_a_full_run_and_a_narrowed_rerun_replaces_it() {
        let run = v(&["bun", "test", "{tests}", "--timeout", "60000"]);
        let src = v(&["src"]);
        assert_eq!(
            expand(&run, &vars(None), Some(&src)),
            v(&["bun", "test", "src", "--timeout", "60000"])
        );
        assert_eq!(
            expand(&run, &vars(Some(&["src/a.test.ts"])), Some(&src)),
            v(&["bun", "test", "src/a.test.ts", "--timeout", "60000"])
        );
        assert_eq!(
            expand(
                &v(&["sh", "-c", "bun test {tests}"]),
                &vars(None),
                Some(&v(&["src", "lib"]))
            ),
            v(&["sh", "-c", "bun test src lib"])
        );
    }

    #[test]
    fn the_0_1_x_output_placeholder_is_left_as_written() {
        // Format v2 names the artifact `{artifact}`; validation refuses 0.1.x recipes.
        assert_eq!(
            expand(&v(&["cp", "x", "{output}"]), &vars(None), None),
            v(&["cp", "x", "{output}"])
        );
    }
}
