//! `cargo xtask lint`: the boundaries the compiler can't check (FR-021,
//! FR-022, FR-024).
//!
//! - Output goes through `cli::output::Output`: no `print!`, `println!`,
//!   `eprint!`, `eprintln!`, `std::io::stdout` or `std::io::stderr` in
//!   `crates/debaser/src/` outside the output sink and the live view's writers.
//! - Questions go through `ask`: no `std::io::stdin` or `read_line` outside `ask/`.
//! - No terminal UI framework and no git library in `Cargo.lock`.
//!
//! Comments and string literals are blanked before the source is searched, so
//! a doc comment may name what it forbids.

use std::path::{Path, PathBuf};

/// Files that may write to the terminal, relative to `crates/debaser/src/`:
/// the plain sink, and the live view's one terminal writer
/// (`live::view::stdout_writer`, which `live/live.rs` and `live/task_view.rs`
/// use; tasks.md's T041 also allowed those two, which no longer write themselves).
const OUTPUT_FILES: [&str; 2] = ["cli/output.rs", "live/view.rs"];
/// The directory that may read standard input, relative to `crates/debaser/src/`.
const INPUT_DIR: &str = "ask/";
/// Crates FR-024 rules out: terminal UI frameworks and in-process git.
const FORBIDDEN_CRATES: [&str; 7] = [
    "ratatui",
    "crossterm",
    "termion",
    "cursive",
    "git2",
    "gix",
    "libgit2-sys",
];

pub fn run(args: &[String]) -> Result<(), String> {
    if let Some(arg) = args.first() {
        return Err(format!("unexpected argument: {arg}\nusage: cargo xtask lint"));
    }
    let problems = check(&crate::repo_root())?;
    if problems.is_empty() {
        println!("lint: output, input and dependency boundaries hold");
        Ok(())
    } else {
        Err(problems.join("\n"))
    }
}

/// Every boundary violation under `root`, one line each.
pub fn check(root: &Path) -> Result<Vec<String>, String> {
    let src = root.join("crates/debaser/src");
    let mut files = Vec::new();
    rust_files(&src, &mut files).map_err(|e| format!("{}: {e}", src.display()))?;
    files.sort();
    let mut problems = Vec::new();
    for file in files {
        let rel = file
            .strip_prefix(&src)
            .unwrap_or(&file)
            .to_string_lossy()
            .replace('\\', "/");
        let text = std::fs::read_to_string(&file).map_err(|e| format!("{}: {e}", file.display()))?;
        let shown = format!("crates/debaser/src/{rel}");
        let may_output = OUTPUT_FILES.contains(&rel.as_str());
        let may_input = rel.starts_with(INPUT_DIR);
        for (line, what) in findings(&code_only(&text)) {
            let allowed = match what.kind {
                Kind::Output => may_output,
                Kind::Input => may_input,
            };
            if !allowed {
                problems.push(format!("{shown}:{line}: {} {}", what.name, what.kind.rule()));
            }
        }
    }
    let lock = root.join("Cargo.lock");
    let text = std::fs::read_to_string(&lock).map_err(|e| format!("{}: {e}", lock.display()))?;
    for name in locked_crates(&text) {
        if FORBIDDEN_CRATES.contains(&name.as_str()) || name.starts_with("gix-") {
            problems.push(format!(
                "Cargo.lock: {name} is not allowed (FR-024: no terminal UI framework, no git library)"
            ));
        }
    }
    Ok(problems)
}

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) -> std::io::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let path = entry?.path();
        if path.is_dir() {
            rust_files(&path, out)?;
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
    Ok(())
}

/// The package names in a `Cargo.lock`.
fn locked_crates(text: &str) -> Vec<String> {
    text.lines()
        .filter_map(|l| l.strip_prefix("name = \""))
        .filter_map(|l| l.strip_suffix('"'))
        .map(str::to_string)
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Output,
    Input,
}

impl Kind {
    fn rule(self) -> &'static str {
        match self {
            Kind::Output => "outside the output boundary: write through cli::output::Output (FR-021)",
            Kind::Input => "outside ask/: ask through ask::Asker (FR-022)",
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
struct Finding {
    name: String,
    kind: Kind,
}

fn is_ident(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// The forbidden names in `code` (comments and literals already blanked), with
/// their 1-based line numbers.
fn findings(code: &str) -> Vec<(usize, Finding)> {
    let mut out = Vec::new();
    for (n, line) in code.lines().enumerate() {
        let chars: Vec<char> = line.chars().collect();
        let mut i = 0;
        while i < chars.len() {
            if !is_ident(chars[i]) || (i > 0 && is_ident(chars[i - 1])) {
                i += 1;
                continue;
            }
            let start = i;
            while i < chars.len() && is_ident(chars[i]) {
                i += 1;
            }
            let word: String = chars[start..i].iter().collect();
            let bang = chars.get(i) == Some(&'!');
            let before: String = chars[..start].iter().collect();
            let after_io = before.trim_end().ends_with("io::") || in_io_group(&before);
            let found = match word.as_str() {
                "print" | "println" | "eprint" | "eprintln" if bang => Some((format!("{word}!"), Kind::Output)),
                "stdout" | "stderr" if after_io => Some((format!("std::io::{word}"), Kind::Output)),
                // A raw write to a descriptor sidesteps `Output` as much as `print!` does.
                "write" if before.trim_end().ends_with("libc::") => Some(("libc::write".to_string(), Kind::Output)),
                "stdin" if after_io => Some(("std::io::stdin".to_string(), Kind::Input)),
                "read_line" => Some(("read_line".to_string(), Kind::Input)),
                _ => None,
            };
            if let Some((name, kind)) = found {
                out.push((n + 1, Finding { name, kind }));
            }
        }
    }
    out
}

/// Whether the text before a name ends inside a `use std::io::{…` group.
fn in_io_group(before: &str) -> bool {
    match before.rfind("io::{") {
        Some(at) => !before[at..].contains('}'),
        None => false,
    }
}

/// `src` with comments and the contents of string and character literals
/// replaced by spaces; line breaks stay, so line numbers hold.
fn code_only(src: &str) -> String {
    let chars: Vec<char> = src.chars().collect();
    let mut out = String::with_capacity(src.len());
    let blank = |out: &mut String, c: char| out.push(if c == '\n' { '\n' } else { ' ' });
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let next = chars.get(i + 1).copied();
        if c == '/' && next == Some('/') {
            while i < chars.len() && chars[i] != '\n' {
                out.push(' ');
                i += 1;
            }
        } else if c == '/' && next == Some('*') {
            let mut depth = 0;
            while i < chars.len() {
                if chars[i] == '/' && chars.get(i + 1) == Some(&'*') {
                    depth += 1;
                    out.push_str("  ");
                    i += 2;
                } else if chars[i] == '*' && chars.get(i + 1) == Some(&'/') {
                    depth -= 1;
                    out.push_str("  ");
                    i += 2;
                    if depth == 0 {
                        break;
                    }
                } else {
                    blank(&mut out, chars[i]);
                    i += 1;
                }
            }
        } else if c == 'r'
            && (i == 0 || !is_ident(chars[i - 1]) || chars[i - 1] == 'b')
            && matches!(next, Some('"' | '#'))
            && raw_quote(&chars, i + 1).is_some()
        {
            let hashes = raw_quote(&chars, i + 1).unwrap_or(0);
            let open = 1 + hashes + 1;
            for _ in 0..open {
                out.push(chars[i]);
                i += 1;
            }
            while i < chars.len() {
                let closes = chars[i] == '"' && (1..=hashes).all(|k| chars.get(i + k) == Some(&'#'));
                if closes {
                    for _ in 0..=hashes {
                        out.push(chars[i]);
                        i += 1;
                    }
                    break;
                }
                blank(&mut out, chars[i]);
                i += 1;
            }
        } else if c == '"' {
            out.push('"');
            i += 1;
            while i < chars.len() && chars[i] != '"' {
                if chars[i] == '\\' {
                    blank(&mut out, chars[i]);
                    i += 1;
                }
                if i < chars.len() {
                    blank(&mut out, chars[i]);
                    i += 1;
                }
            }
            if i < chars.len() {
                out.push('"');
                i += 1;
            }
        } else if c == '\'' && char_literal_end(&chars, i).is_some() {
            let end = char_literal_end(&chars, i).unwrap_or(i);
            out.push('\'');
            for &ch in &chars[i + 1..end] {
                blank(&mut out, ch);
            }
            out.push('\'');
            i = end + 1;
        } else {
            out.push(c);
            i += 1;
        }
    }
    out
}

/// After an `r` at `at - 1`: the number of `#` before the opening quote of a raw string.
fn raw_quote(chars: &[char], at: usize) -> Option<usize> {
    let mut hashes = 0;
    while chars.get(at + hashes) == Some(&'#') {
        hashes += 1;
    }
    (chars.get(at + hashes) == Some(&'"')).then_some(hashes)
}

/// The index of the closing quote when `chars[at]` opens a character literal
/// (`'a'`, `'\n'`, `'\u{..}'`), or `None` for a lifetime (`'a`).
fn char_literal_end(chars: &[char], at: usize) -> Option<usize> {
    match chars.get(at + 1)? {
        '\\' => (at + 3..chars.len().min(at + 12)).find(|&j| chars[j] == '\''),
        _ => (chars.get(at + 2) == Some(&'\'')).then_some(at + 2),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A fixture tree with `files` under `crates/debaser/src/` and a `Cargo.lock`
    /// naming `crates`; removed on drop.
    struct Tree(PathBuf);
    impl Tree {
        fn new(tag: &str, files: &[(&str, &str)], crates: &[&str]) -> Tree {
            let root = std::env::temp_dir().join(format!("xtask-lint-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            std::fs::create_dir_all(root.join("crates/debaser/src")).unwrap();
            for (path, text) in files {
                let path = root.join("crates/debaser/src").join(path);
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                std::fs::write(path, text).unwrap();
            }
            let lock: String = crates
                .iter()
                .map(|c| format!("[[package]]\nname = \"{c}\"\nversion = \"1.0.0\"\n\n"))
                .collect();
            std::fs::write(root.join("Cargo.lock"), format!("version = 4\n\n{lock}")).unwrap();
            Tree(root)
        }
        fn problems(&self) -> Vec<String> {
            check(&self.0).unwrap()
        }
    }
    impl Drop for Tree {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn printing_outside_the_output_sink_is_refused() {
        let t = Tree::new(
            "print",
            &[
                (
                    "run/build.rs",
                    "fn f() {\n    println!(\"x\");\n    eprint!(\"y\");\n}\n",
                ),
                (
                    "core/x.rs",
                    "fn g() { let _ = std::io::stdout(); }\nuse std::io::{self, Write, stderr};\n",
                ),
                (
                    "cli/output.rs",
                    "fn h() { print!(\"ok\"); let _ = std::io::stderr(); }\n",
                ),
                ("live/task_view.rs", "fn k() { let _ = io::stdout(); }\n"),
                (
                    "cli/commands/mod.rs",
                    "fn m() { unsafe { libc::write(1, p, n) }; let _ = f.write(b); }\n",
                ),
                ("live/view.rs", "fn n() { unsafe { libc::write(1, p, n) }; }\n"),
            ],
            &["serde"],
        );
        assert_eq!(
            t.problems(),
            [
                "crates/debaser/src/cli/commands/mod.rs:1: libc::write outside the output boundary: write through cli::output::Output (FR-021)",
                "crates/debaser/src/core/x.rs:1: std::io::stdout outside the output boundary: write through cli::output::Output (FR-021)",
                "crates/debaser/src/core/x.rs:2: std::io::stderr outside the output boundary: write through cli::output::Output (FR-021)",
                "crates/debaser/src/live/task_view.rs:1: std::io::stdout outside the output boundary: write through cli::output::Output (FR-021)",
                "crates/debaser/src/run/build.rs:2: println! outside the output boundary: write through cli::output::Output (FR-021)",
                "crates/debaser/src/run/build.rs:3: eprint! outside the output boundary: write through cli::output::Output (FR-021)",
            ]
        );
    }

    #[test]
    fn reading_standard_input_outside_ask_is_refused() {
        let t = Tree::new(
            "stdin",
            &[
                (
                    "run/move_cmd.rs",
                    "fn f(r: &mut impl BufRead) {\n    let _ = std::io::stdin();\n    r.read_line(&mut s);\n}\n",
                ),
                (
                    "ask/mod.rs",
                    "fn g() { let _ = std::io::stdin(); r.read_line(&mut s); }\n",
                ),
            ],
            &[],
        );
        assert_eq!(
            t.problems(),
            [
                "crates/debaser/src/run/move_cmd.rs:2: std::io::stdin outside ask/: ask through ask::Asker (FR-022)",
                "crates/debaser/src/run/move_cmd.rs:3: read_line outside ask/: ask through ask::Asker (FR-022)",
            ]
        );
    }

    #[test]
    fn comments_strings_and_similar_names_are_not_findings() {
        let t = Tree::new(
            "quiet",
            &[(
                "core/doc.rs",
                concat!(
                    "//! No `println!` here, and no std::io::stdin either.\n",
                    "/* print!(\"a\") /* nested */ eprintln!() */\n",
                    "const A: &str = \"println!(x) std::io::stdout()\";\n",
                    "const B: &str = r#\"read_line \"quoted\" eprint!\"#;\n",
                    "const C: char = '\"'; fn f<'a>(x: &'a str) -> &'a str { x }\n",
                    "fn sprint() {} fn g() { my_println!(); out.stdout_text(); Stdio::inherit(); }\n",
                ),
            )],
            &[],
        );
        assert_eq!(t.problems(), Vec::<String>::new());
    }

    #[test]
    fn a_terminal_ui_framework_or_git_library_in_the_lock_file_is_refused() {
        let t = Tree::new(
            "crates",
            &[],
            &["serde", "crossterm", "git2", "gix-hash", "gixx", "termion"],
        );
        assert_eq!(
            t.problems(),
            [
                "Cargo.lock: crossterm is not allowed (FR-024: no terminal UI framework, no git library)",
                "Cargo.lock: git2 is not allowed (FR-024: no terminal UI framework, no git library)",
                "Cargo.lock: gix-hash is not allowed (FR-024: no terminal UI framework, no git library)",
                "Cargo.lock: termion is not allowed (FR-024: no terminal UI framework, no git library)",
            ]
        );
    }

    #[test]
    fn the_repository_holds_its_boundaries() {
        assert_eq!(check(&crate::repo_root()).unwrap(), Vec::<String>::new());
    }
}
