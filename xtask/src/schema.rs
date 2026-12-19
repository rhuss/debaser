//! `cargo xtask schema [--check]` and `cargo xtask schema check-guide` (T110,
//! T115; FR-028, FR-033, SC-010).
//!
//! `schema` writes `schemas/recipe-2.json`, `schemas/patches-2.json` and
//! `schemas/shared-1.json` (spec 014) from
//! the types the loaders read (`debaser::schemas`); `--check` fails when a
//! committed file differs from the generated one. `check-guide` reads every
//! recipe example in the guide (a `[source,toml]` block whose first line that
//! is neither blank nor a comment is `version = 2`) with the debaser loader.

use std::path::{Path, PathBuf};

use debaser::recipes::validate::{LayerKind, parse_recipe};

const USAGE: &str = "usage: cargo xtask schema [--check] | cargo xtask schema check-guide";

/// The schema files and their generated content.
fn generated() -> [(&'static str, String); 3] {
    [
        (
            "schemas/recipe-2.json",
            debaser::schemas::text(&debaser::schemas::recipe()),
        ),
        (
            "schemas/patches-2.json",
            debaser::schemas::text(&debaser::schemas::patches()),
        ),
        (
            "schemas/shared-1.json",
            debaser::schemas::text(&debaser::schemas::shared()),
        ),
    ]
}

pub fn run(args: &[String]) -> Result<(), String> {
    let root = crate::repo_root();
    match args.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
        [] => write(&root),
        ["--check"] => check(&root),
        ["check-guide"] => check_guide(&root.join("docs/guide/content")),
        _ => Err(USAGE.into()),
    }
}

fn write(root: &Path) -> Result<(), String> {
    for (path, text) in generated() {
        let file = root.join(path);
        std::fs::create_dir_all(file.parent().expect("schema files live in schemas/"))
            .map_err(|e| format!("{}: {e}", file.display()))?;
        std::fs::write(&file, text).map_err(|e| format!("{path}: {e}"))?;
        println!("wrote {path}");
    }
    Ok(())
}

fn check(root: &Path) -> Result<(), String> {
    let stale: Vec<&str> = generated()
        .iter()
        .filter(|(path, text)| std::fs::read_to_string(root.join(path)).ok().as_deref() != Some(text.as_str()))
        .map(|(path, _)| *path)
        .collect();
    if stale.is_empty() {
        println!("schemas are up to date");
        return Ok(());
    }
    Err(format!(
        "{} differ{} from the recipe, patch list and shared file types; run cargo xtask schema and commit the result",
        stale.join(" and "),
        if stale.len() == 1 { "s" } else { "" }
    ))
}

/// A recipe example in a guide page: the page, the line of its first content
/// line, and its text.
#[derive(Debug, PartialEq)]
pub struct Example {
    pub page: PathBuf,
    pub line: usize,
    pub text: String,
}

/// The recipe examples of one AsciiDoc page: `[source,toml]` (with any further
/// attributes) followed by a `----` delimited block whose first line that is
/// neither blank nor a `#` comment is `version = 2`.
pub fn examples_in(page: &Path, adoc: &str) -> Vec<Example> {
    let lines: Vec<&str> = adoc.lines().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let is_toml = lines[i].trim_end().starts_with("[source,toml");
        if !(is_toml && lines.get(i + 1).is_some_and(|l| l.trim_end() == "----")) {
            i += 1;
            continue;
        }
        let start = i + 2;
        let end = (start..lines.len())
            .find(|&j| lines[j].trim_end() == "----")
            .unwrap_or(lines.len());
        let body = &lines[start..end];
        let first = body
            .iter()
            .map(|l| l.trim())
            .find(|l| !l.is_empty() && !l.starts_with('#'));
        if first == Some("version = 2") {
            out.push(Example {
                page: page.to_path_buf(),
                line: start + 1,
                text: body.iter().map(|l| format!("{l}\n")).collect(),
            });
        }
        i = end + 1;
    }
    out
}

/// The layer an example is written for: a base recipe names itself or its
/// detect files, a project recipe its repository; anything else is read as a
/// local recipe (the repository layer allows the same keys).
pub fn kind_of(text: &str) -> LayerKind {
    let keys = toml::from_str::<toml::Table>(text).unwrap_or_default();
    if keys.contains_key("name") || keys.contains_key("detect_files") {
        LayerKind::Base
    } else if keys.contains_key("repository") {
        LayerKind::Project
    } else {
        LayerKind::Local
    }
}

/// Every `.adoc` file below `dir`, sorted.
fn pages(dir: &Path) -> Result<Vec<PathBuf>, String> {
    let mut out = Vec::new();
    let mut todo = vec![dir.to_path_buf()];
    while let Some(d) = todo.pop() {
        for entry in std::fs::read_dir(&d).map_err(|e| format!("{}: {e}", d.display()))? {
            let path = entry.map_err(|e| e.to_string())?.path();
            if path.is_dir() {
                todo.push(path);
            } else if path.extension().is_some_and(|e| e == "adoc") {
                out.push(path);
            }
        }
    }
    out.sort();
    Ok(out)
}

fn check_guide(content: &Path) -> Result<(), String> {
    let root = crate::repo_root();
    let mut examples = Vec::new();
    for page in pages(content)? {
        let adoc = std::fs::read_to_string(&page).map_err(|e| format!("{}: {e}", page.display()))?;
        examples.extend(examples_in(&page, &adoc));
    }
    let mut failures = Vec::new();
    for ex in &examples {
        let at = format!(
            "{}:{}",
            ex.page.strip_prefix(&root).unwrap_or(&ex.page).display(),
            ex.line
        );
        if let Err(e) = parse_recipe(&ex.text, "recipe.toml", kind_of(&ex.text)) {
            let mut message = format!("{at}: {e}");
            for line in e.lines() {
                message.push('\n');
                message.push_str(line);
            }
            failures.push(message);
        }
    }
    if examples.is_empty() {
        return Err(format!(
            "no recipe examples (version = 2) found below {}",
            content.display()
        ));
    }
    if failures.is_empty() {
        println!(
            "{} recipe examples in the guide pass the debaser loader",
            examples.len()
        );
        return Ok(());
    }
    Err(failures.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_command_line_is_checked() {
        for args in [&["--bogus"][..], &["check-guide", "x"], &["--check", "--check"]] {
            let args: Vec<String> = args.iter().map(|s| s.to_string()).collect();
            assert_eq!(run(&args), Err(USAGE.to_string()));
        }
    }

    #[test]
    fn the_committed_schemas_are_the_generated_ones() {
        check(&crate::repo_root()).unwrap();
    }

    #[test]
    fn only_whole_v2_recipe_blocks_are_examples() {
        let adoc = "= Page\n\n[source,toml]\n----\n#:schema https://x\n# a comment\n\nversion = 2\n[[steps]]\n----\n\n\
                    [source,toml]\n----\n[artifact]\npath = \"x\"\n----\n\n[source,bash]\n----\nversion = 2\n----\n\n\
                    [source,toml,subs=\"attributes+\"]\n----\nversion = 2\n----\n[source,toml]\nnot a block\n";
        let found = examples_in(Path::new("p.adoc"), adoc);
        assert_eq!(
            found.iter().map(|e| (e.line, e.text.as_str())).collect::<Vec<_>>(),
            [
                (5, "#:schema https://x\n# a comment\n\nversion = 2\n[[steps]]\n"),
                (25, "version = 2\n")
            ]
        );
    }

    #[test]
    fn an_example_is_read_as_the_layer_it_is_written_for() {
        assert_eq!(kind_of("version = 2\nname = \"x\""), LayerKind::Base);
        assert_eq!(kind_of("version = 2\ndetect_files = []"), LayerKind::Base);
        assert_eq!(kind_of("version = 2\nrepository = \"a/b\""), LayerKind::Project);
        assert_eq!(kind_of("version = 2\nbase = \"bun-ts\""), LayerKind::Local);
        assert_eq!(kind_of("not toml ="), LayerKind::Local);
    }
}
