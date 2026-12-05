//! Recipe validation with positions and suggestions (contracts/recipe-v2.md
//! "Error messages", FR-030, FR-031).
//!
//! A recipe is read twice. First the spanned TOML document is walked by hand,
//! so every refusal can name the file, line and column, the key path and what
//! was expected. Then serde reads it into [`RecipeFile`], which can no longer
//! fail for a document the walk accepted (if it does, its message is passed on
//! with its position). The key lists here must equal the fields of the types in
//! `recipes::format`; a test compares them with the generated schema.

use std::ops::Range;

use toml::Spanned;
use toml::de::{DeTable, DeValue};

use crate::core::errors::{Error, Result};
use crate::core::patchlist::is_repo_name;
use crate::recipes::format::{ParserName, PromptName, RecipeFile, VERSION};

/// Which kind of layer a recipe file is; some keys are allowed only in some.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayerKind {
    /// A built-in base recipe (`base:<name>`).
    Base,
    /// A built-in project recipe (`project:<owner/repo>`).
    Project,
    /// `.debaser/recipe.toml` at the upstream tip.
    Repository,
    /// `recipe.toml` in debaser's directory.
    Local,
}

/// The hint below syntax and unknown-key errors.
pub const SCHEMA_HINT: &str = "  see debaser recipe schema";

pub(crate) const TOP_KEYS: &[&str] = &[
    "version",
    "name",
    "repository",
    "detect_files",
    "base",
    "project",
    "replace_steps",
    "temporary_files",
    "dependencies",
    "artifact",
    "steps",
    "prompts",
];
pub(crate) const DEPENDENCY_KEYS: &[&str] = &["step", "when_changed", "marker"];
pub(crate) const ARTIFACT_KEYS: &[&str] = &["path", "install_to", "after_install"];
pub(crate) const STEP_KEYS: &[&str] = &["name", "run", "parser", "timeout", "before", "after", "tests"];
pub(crate) const PROMPT_KEYS: &[&str] = &["text", "file"];

/// Reads one recipe file, refusing it with debaser's wording. `file` is how
/// messages name it: the local path, `.debaser/recipe.toml at <sha7>`, or
/// `<name> recipe` for a built-in one.
pub fn parse_recipe(text: &str, file: &str, kind: LayerKind) -> Result<RecipeFile> {
    let check = Check { text, file, kind };
    let doc = DeTable::parse(text).map_err(|e| {
        let message = match e.span() {
            Some(span) => format!("{}: {}", check.at(span), e.message()),
            None => format!("{file}: {}", e.message()),
        };
        Error::explained(message, vec![SCHEMA_HINT.into()])
    })?;
    let root = doc.get_ref();
    check.version(root)?;
    check.top(root)?;
    toml::from_str::<RecipeFile>(text).map_err(|e| {
        Error::msg(match e.span() {
            Some(span) => format!("{}: {}", check.at(span), e.message()),
            None => format!("{file}: {}", e.message()),
        })
    })
}

/// 1-based line and column (in characters) of byte `offset` in `text`.
pub(crate) fn line_col(text: &str, offset: usize) -> (usize, usize) {
    let before = &text[..offset.min(text.len())];
    let line = before.matches('\n').count() + 1;
    let col = before.rsplit('\n').next().unwrap_or("").chars().count() + 1;
    (line, col)
}

/// Levenshtein distance between `a` and `b`, in characters.
pub(crate) fn distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut diagonal = row[0];
        row[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let above = row[j + 1];
            row[j + 1] = (diagonal + usize::from(ca != *cb)).min(row[j] + 1).min(above + 1);
            diagonal = above;
        }
    }
    row[b.len()]
}

/// The known key closest to `key`, when it is at most two edits away (the
/// first in `known` order on a tie).
pub(crate) fn closest<'k>(key: &str, known: &[&'k str]) -> Option<&'k str> {
    known
        .iter()
        .map(|k| (distance(key, k), *k))
        .filter(|(d, _)| *d <= 2)
        .min_by_key(|(d, _)| *d)
        .map(|(_, k)| k)
}

type Key<'i> = Spanned<std::borrow::Cow<'i, str>>;
type Value<'i> = Spanned<DeValue<'i>>;

/// A table's entries in the order they appear in the file.
fn entries<'t, 'i>(table: &'t DeTable<'i>) -> Vec<(&'t Key<'i>, &'t Value<'i>)> {
    let mut all: Vec<_> = table.iter().collect();
    all.sort_by_key(|(k, _)| k.span().start);
    all
}

struct Check<'a> {
    text: &'a str,
    file: &'a str,
    kind: LayerKind,
}

impl Check<'_> {
    /// `<file>:<line>:<col>` of a span's start.
    fn at(&self, span: Range<usize>) -> String {
        let (line, col) = line_col(self.text, span.start);
        format!("{}:{line}:{col}", self.file)
    }

    fn fail(&self, span: Range<usize>, what: String) -> Error {
        Error::msg(format!("{}: {what}", self.at(span)))
    }

    fn must(&self, value: &Value, path: &str, expected: &str) -> Error {
        self.fail(value.span(), format!("{path} must be {expected}"))
    }

    fn required(&self, path: &str) -> Error {
        Error::msg(format!("{}: {path} is required", self.file))
    }

    /// Refuses the first key of `table` not in `known`, suggesting the closest one.
    fn known_keys(&self, table: &DeTable, known: &[&str], prefix: &str) -> Result<()> {
        for (key, _) in entries(table) {
            let name = key.get_ref().as_ref();
            if known.contains(&name) {
                continue;
            }
            let mut lines = Vec::new();
            if let Some(near) = closest(name, known) {
                lines.push(format!("  did you mean {prefix}{near}?"));
            }
            lines.push(SCHEMA_HINT.into());
            return Err(Error::explained(
                format!("{}: unknown key {prefix}{name}", self.at(key.span())),
                lines,
            ));
        }
        Ok(())
    }

    /// The format version: none is a 0.1.x recipe (FR-031), above 2 a newer one.
    fn version(&self, root: &DeTable) -> Result<()> {
        let Some(value) = root.get("version") else {
            return Err(Error::explained(
                format!("{} uses the recipe format of debaser 0.1.x", self.file),
                vec![
                    "  rewrite it in the current format: debaser recipe schema prints it,".into(),
                    "  and https://ro14nd.de/debaser/ describes each key".into(),
                ],
            ));
        };
        let number = match value.get_ref() {
            DeValue::Integer(n) => i128::from_str_radix(n.as_str(), n.radix()).ok(),
            _ => None,
        };
        match number {
            Some(n) if n == i128::from(VERSION) => Ok(()),
            Some(n) if n > i128::from(VERSION) => Err(Error::msg(format!(
                "{}: version {n} is newer than this debaser understands ({VERSION}); upgrade debaser",
                self.file
            ))),
            _ => Err(self.must(value, "version", &VERSION.to_string())),
        }
    }

    /// The layers a top-level key is limited to, when this file's kind is not one of them.
    fn misplaced(&self, key: &str) -> Option<&'static str> {
        use LayerKind::*;
        match key {
            "name" | "detect_files" if self.kind != Base => Some("built-in base recipes"),
            "repository" if self.kind != Project => Some("built-in project recipes"),
            "base" | "replace_steps" if self.kind == Base => Some("project, repository and local recipes"),
            _ => None,
        }
    }

    fn top(&self, root: &DeTable) -> Result<()> {
        self.known_keys(root, TOP_KEYS, "")?;
        for (key, value) in entries(root) {
            let name = key.get_ref().as_ref();
            if let Some(layers) = self.misplaced(name) {
                return Err(self.fail(key.span(), format!("{name} is only allowed in {layers}")));
            }
            match name {
                "name" | "base" | "project" => {
                    self.string(value, name)?;
                }
                "repository" => {
                    if !is_repo_name(self.string(value, name)?) {
                        return Err(self.must(value, name, "owner/repo"));
                    }
                }
                "detect_files" | "temporary_files" => self.strings(value, name)?,
                "replace_steps" => self.boolean(value, name)?,
                "dependencies" => self.dependencies(value)?,
                "artifact" => self.artifact(value)?,
                "steps" => self.steps(value)?,
                "prompts" => self.prompts(value)?,
                _ => {} // `version`, checked first
            }
        }
        Ok(())
    }

    fn string<'v>(&self, value: &'v Value, path: &str) -> Result<&'v str> {
        match value.get_ref() {
            DeValue::String(s) => Ok(s),
            _ => Err(self.must(value, path, "a string")),
        }
    }

    fn boolean(&self, value: &Value, path: &str) -> Result<()> {
        match value.get_ref() {
            DeValue::Boolean(_) => Ok(()),
            _ => Err(self.must(value, path, "true or false")),
        }
    }

    /// An array of strings; the position is that of the first item that isn't one.
    fn strings(&self, value: &Value, path: &str) -> Result<()> {
        self.string_list(value, path, "an array of strings").map(|_| ())
    }

    /// A command or test scope: a non-empty array of strings.
    fn command(&self, value: &Value, path: &str) -> Result<()> {
        let expected = "a non-empty array of strings";
        if self.string_list(value, path, expected)? == 0 {
            return Err(self.must(value, path, expected));
        }
        Ok(())
    }

    fn string_list(&self, value: &Value, path: &str, expected: &str) -> Result<usize> {
        let DeValue::Array(items) = value.get_ref() else {
            return Err(self.must(value, path, expected));
        };
        if let Some(bad) = items.iter().find(|v| !matches!(v.get_ref(), DeValue::String(_))) {
            return Err(self.must(bad, path, expected));
        }
        Ok(items.len())
    }

    fn table<'v, 'i>(&self, value: &'v Value<'i>, path: &str, expected: &str) -> Result<&'v DeTable<'i>> {
        match value.get_ref() {
            DeValue::Table(t) => Ok(t),
            _ => Err(self.must(value, path, expected)),
        }
    }

    fn dependencies(&self, value: &Value) -> Result<()> {
        let table = self.table(value, "dependencies", "a table")?;
        self.known_keys(table, DEPENDENCY_KEYS, "dependencies.")?;
        for (key, value) in entries(table) {
            let path = format!("dependencies.{}", key.get_ref());
            match key.get_ref().as_ref() {
                "when_changed" => self.strings(value, &path)?,
                _ => {
                    self.string(value, &path)?;
                }
            }
        }
        Ok(())
    }

    fn artifact(&self, value: &Value) -> Result<()> {
        let table = self.table(value, "artifact", "a table")?;
        self.known_keys(table, ARTIFACT_KEYS, "artifact.")?;
        for (key, value) in entries(table) {
            let path = format!("artifact.{}", key.get_ref());
            match key.get_ref().as_ref() {
                // An empty command switches an inherited one off.
                "after_install" => self.strings(value, &path)?,
                _ => {
                    self.string(value, &path)?;
                }
            }
        }
        Ok(())
    }

    fn steps(&self, value: &Value) -> Result<()> {
        let DeValue::Array(items) = value.get_ref() else {
            return Err(self.must(value, "steps", "an array of tables ([[steps]])"));
        };
        let mut seen: Vec<&str> = Vec::new();
        for (i, item) in items.iter().enumerate() {
            let at = format!("steps[{i}]");
            let step = self.table(item, &at, "a table")?;
            self.known_keys(step, STEP_KEYS, &format!("{at}."))?;
            for required in ["name", "run"] {
                if !step.contains_key(required) {
                    return Err(self.required(&format!("{at}.{required}")));
                }
            }
            for (key, value) in entries(step) {
                let path = format!("{at}.{}", key.get_ref());
                match key.get_ref().as_ref() {
                    "name" => {
                        let name = self.string(value, &path)?;
                        if seen.contains(&name) {
                            return Err(self.fail(value.span(), format!("step {name} appears twice")));
                        }
                        seen.push(name);
                    }
                    "run" | "tests" => self.command(value, &path)?,
                    "parser" => {
                        let known = ParserName::ALL.map(ParserName::as_str);
                        let name = self.string(value, &path)?;
                        if !known.contains(&name) {
                            // A misspelt parser would silently fall back to the generic log scan.
                            return Err(self.must(value, &path, &format!("one of {}", known.join(", "))));
                        }
                    }
                    "timeout" => {
                        let positive = match value.get_ref() {
                            DeValue::Integer(n) => i128::from_str_radix(n.as_str(), n.radix()).is_ok_and(|n| n > 0),
                            DeValue::Float(f) => f.as_str().parse::<f64>().is_ok_and(|f| f > 0.0),
                            _ => false,
                        };
                        if !positive {
                            return Err(self.must(value, &path, "a positive number of seconds"));
                        }
                    }
                    _ => {
                        self.string(value, &path)?;
                    }
                }
            }
        }
        Ok(())
    }

    fn prompts(&self, value: &Value) -> Result<()> {
        let table = self.table(value, "prompts", "a table")?;
        let names = PromptName::ALL.map(PromptName::as_str);
        self.known_keys(table, &names, "prompts.")?;
        for (key, value) in entries(table) {
            let at = format!("prompts.{}", key.get_ref());
            let prompt = self.table(value, &at, "a table with text or file")?;
            self.known_keys(prompt, PROMPT_KEYS, &format!("{at}."))?;
            if prompt.len() != 1 {
                return Err(self.fail(key.span(), format!("{at} needs exactly one of text and file")));
            }
            for (key, value) in entries(prompt) {
                self.string(value, &format!("{at}.{}", key.get_ref()))?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use LayerKind::*;

    /// The whole message as debaser prints it, without the `debaser: ` prefix.
    fn refused(text: &str, kind: LayerKind) -> String {
        let err = parse_recipe(text, "/d/recipe.toml", kind).unwrap_err();
        let mut all = vec![err.to_string()];
        all.extend(err.lines().iter().cloned());
        all.join("\n")
    }

    #[test]
    fn a_toml_syntax_error_names_the_file_line_and_column() {
        assert_eq!(
            refused("version = 2\nsteps = [", Local),
            "/d/recipe.toml:2:10: unclosed array, expected `]`\n  see debaser recipe schema"
        );
        assert_eq!(
            refused("version = 2\nproject = \"a\"\nproject = \"b\"\n", Local),
            "/d/recipe.toml:3:1: duplicate key\n  see debaser recipe schema"
        );
    }

    #[test]
    fn an_unknown_key_is_refused_with_the_closest_known_key() {
        assert_eq!(
            refused("version = 2\n\n[artefact]\npath = \"x\"\n", Local),
            "/d/recipe.toml:3:2: unknown key artefact\n  did you mean artifact?\n  see debaser recipe schema"
        );
        assert_eq!(
            refused(
                "version = 2\n[[steps]]\nname = \"a\"\nrun = [\"a\"]\nparsr = \"tsc\"\n",
                Local
            ),
            "/d/recipe.toml:5:1: unknown key steps[0].parsr\n  did you mean steps[0].parser?\n  see debaser recipe schema"
        );
    }

    #[test]
    fn an_unknown_key_far_from_every_known_one_gets_no_suggestion() {
        assert_eq!(
            refused(
                "version = 2\n[[steps]]\nname = \"a\"\nrun = [\"a\"]\ncolour = \"red\"\n",
                Local
            ),
            "/d/recipe.toml:5:1: unknown key steps[0].colour\n  see debaser recipe schema"
        );
        assert_eq!(
            refused("version = 2\n[prompts.review]\ntext = \"x\"\n", Local),
            "/d/recipe.toml:2:10: unknown key prompts.review\n  see debaser recipe schema"
        );
    }

    #[test]
    fn a_wrong_type_names_the_key_path_and_what_was_expected() {
        let cases = [
            (
                "version = 2\n[artifact]\npath = 3\n",
                "3:8: artifact.path must be a string",
            ),
            (
                "version = 2\ntemporary_files = [\"a\", 1]\n",
                "2:25: temporary_files must be an array of strings",
            ),
            (
                "version = 2\nreplace_steps = \"yes\"\n",
                "2:17: replace_steps must be true or false",
            ),
            (
                "version = 2\n[[steps]]\nname = \"t\"\nrun = []\n",
                "4:7: steps[0].run must be a non-empty array of strings",
            ),
            (
                "version = 2\n[[steps]]\nname = \"t\"\nrun = [\"t\"]\ntests = \"src\"\n",
                "5:9: steps[0].tests must be a non-empty array of strings",
            ),
            (
                "version = 2\n[[steps]]\nname = \"t\"\nrun = [\"t\"]\nparser = \"bun-tset\"\n",
                "5:10: steps[0].parser must be one of bun-test, tsc, cargo-test, generic",
            ),
            (
                "version = 2\n[[steps]]\nname = \"t\"\nrun = [\"t\"]\ntimeout = 0\n",
                "5:11: steps[0].timeout must be a positive number of seconds",
            ),
            (
                "version = 2\n[steps]\nname = \"t\"\n",
                "2:1: steps must be an array of tables ([[steps]])",
            ),
            (
                "version = 2\n[prompts]\ncheck = \"fix it\"\n",
                "3:9: prompts.check must be a table with text or file",
            ),
            ("version = 2\ndependencies = []\n", "2:16: dependencies must be a table"),
            ("version = 2.0\n", "1:11: version must be 2"),
            ("version = 1\n", "1:11: version must be 2"),
        ];
        for (text, want) in cases {
            assert_eq!(refused(text, Local), format!("/d/recipe.toml:{want}"), "{text}");
        }
    }

    #[test]
    fn a_missing_required_key_names_the_file_and_path() {
        assert_eq!(
            refused(
                "version = 2\n[[steps]]\nname = \"a\"\nrun = [\"a\"]\n[[steps]]\nname = \"b\"\n",
                Local
            ),
            "/d/recipe.toml: steps[1].run is required"
        );
        assert_eq!(
            refused("version = 2\n[[steps]]\nrun = [\"a\"]\n", Local),
            "/d/recipe.toml: steps[0].name is required"
        );
    }

    #[test]
    fn a_prompt_needs_exactly_one_of_text_and_file() {
        assert_eq!(
            refused(
                "version = 2\n[prompts.check]\ntext = \"x\"\nfile = \"check.md\"\n",
                Local
            ),
            "/d/recipe.toml:2:10: prompts.check needs exactly one of text and file"
        );
        assert_eq!(
            refused("version = 2\n[prompts.handoff]\n", Local),
            "/d/recipe.toml:2:10: prompts.handoff needs exactly one of text and file"
        );
    }

    #[test]
    fn a_recipe_without_a_version_is_named_a_0_1_x_recipe() {
        let old = "extends = \"bun-ts\"\n[install]\ntriggers = [\"bun.lock\"]\n";
        assert_eq!(
            refused(old, Local),
            "/d/recipe.toml uses the recipe format of debaser 0.1.x\n  rewrite it in the current format: debaser recipe schema prints it,\n  and https://ro14nd.de/debaser/ describes each key"
        );
        let err = parse_recipe(old, ".debaser/recipe.toml at abc1234", Repository).unwrap_err();
        assert_eq!(
            err.to_string(),
            ".debaser/recipe.toml at abc1234 uses the recipe format of debaser 0.1.x"
        );
    }

    #[test]
    fn a_newer_version_is_refused_as_written_by_a_newer_debaser() {
        // Keys a newer format adds are not reported: the version comes first.
        assert_eq!(
            refused("version = 3\nfuture = true\n", Local),
            "/d/recipe.toml: version 3 is newer than this debaser understands (2); upgrade debaser"
        );
    }

    #[test]
    fn a_key_outside_its_layers_is_refused() {
        let cases = [
            (
                "version = 2\nname = \"mine\"\n",
                Local,
                "2:1: name is only allowed in built-in base recipes",
            ),
            (
                "version = 2\ndetect_files = [\"x\"]\n",
                Repository,
                "2:1: detect_files is only allowed in built-in base recipes",
            ),
            (
                "version = 2\nrepository = \"a/b\"\n",
                Local,
                "2:1: repository is only allowed in built-in project recipes",
            ),
            (
                "version = 2\nrepository = \"a/b\"\n",
                Base,
                "2:1: repository is only allowed in built-in project recipes",
            ),
            (
                "version = 2\nbase = \"bun-ts\"\n",
                Base,
                "2:1: base is only allowed in project, repository and local recipes",
            ),
            (
                "version = 2\nreplace_steps = true\n",
                Base,
                "2:1: replace_steps is only allowed in project, repository and local recipes",
            ),
        ];
        for (text, kind, want) in cases {
            assert_eq!(refused(text, kind), format!("/d/recipe.toml:{want}"), "{text}");
        }
        assert!(parse_recipe("version = 2\nname = \"x\"\ndetect_files = []\n", "x", Base).is_ok());
        assert!(parse_recipe("version = 2\nrepository = \"a/b\"\nbase = \"x\"\n", "x", Project).is_ok());
        assert!(parse_recipe("version = 2\nbase = \"x\"\nreplace_steps = true\n", "x", Repository).is_ok());
    }

    #[test]
    fn a_step_name_may_appear_only_once_in_a_file() {
        assert_eq!(
            refused(
                "version = 2\n[[steps]]\nname = \"a\"\nrun = [\"a\"]\n[[steps]]\nname = \"a\"\nrun = [\"b\"]\n",
                Local
            ),
            "/d/recipe.toml:6:8: step a appears twice"
        );
    }

    #[test]
    fn a_valid_recipe_reads_into_the_recipe_types() {
        let r = parse_recipe(
            "version = 2\nbase = \"bun-ts\"\ntemporary_files = [\"*.tmp\"]\n[artifact]\nafter_install = []\n[[steps]]\nname = \"t\"\nrun = [\"t\"]\ntimeout = 1.5\n[prompts.check]\nfile = \"check.md\"\n",
            "x",
            Local,
        )
        .unwrap();
        assert_eq!(r.base.as_deref(), Some("bun-ts"));
        assert_eq!(r.artifact.unwrap().after_install, Some(vec![]));
        assert_eq!(r.steps.unwrap()[0].timeout, Some(1.5));
        assert_eq!(r.prompts.unwrap().check.unwrap().file.as_deref(), Some("check.md"));
    }

    #[test]
    fn positions_count_characters_and_lines_from_one() {
        assert_eq!(line_col("ab\ncd", 0), (1, 1));
        assert_eq!(line_col("ab\ncd", 4), (2, 2));
        assert_eq!(line_col("é = 1\nx", 3), (1, 3));
        assert_eq!(
            refused("version = 2\nproject = \"é\" x", Local)
                .lines()
                .next()
                .unwrap()
                .split(": ")
                .next(),
            Some("/d/recipe.toml:2:15")
        );
    }

    #[test]
    fn suggestions_come_from_at_most_two_edits() {
        assert_eq!(distance("kitten", "sitting"), 3);
        assert_eq!(distance("", "abc"), 3);
        assert_eq!(distance("tset", "test"), 2);
        assert_eq!(closest("artefact", TOP_KEYS), Some("artifact"));
        assert_eq!(closest("temporary_file", TOP_KEYS), Some("temporary_files"));
        assert_eq!(closest("leftovers", TOP_KEYS), None);
    }

    /// The key lists match the recipe types, through the generated schema.
    #[cfg(feature = "schema")]
    #[test]
    fn the_key_lists_match_the_recipe_types() {
        let schema = serde_json::to_value(schemars::schema_for!(RecipeFile)).unwrap();
        let keys = |v: &serde_json::Value| -> Vec<String> {
            let mut k: Vec<String> = v["properties"].as_object().unwrap().keys().cloned().collect();
            k.sort();
            k
        };
        let sorted = |l: &[&str]| -> Vec<String> {
            let mut k: Vec<String> = l.iter().map(|s| s.to_string()).collect();
            k.sort();
            k
        };
        let defs = &schema["$defs"];
        assert_eq!(keys(&schema), sorted(TOP_KEYS));
        assert_eq!(keys(&defs["Dependencies"]), sorted(DEPENDENCY_KEYS));
        assert_eq!(keys(&defs["Artifact"]), sorted(ARTIFACT_KEYS));
        assert_eq!(keys(&defs["Step"]), sorted(STEP_KEYS));
        assert_eq!(keys(&defs["PromptOverride"]), sorted(PROMPT_KEYS));
        assert_eq!(keys(&defs["Prompts"]), sorted(&PromptName::ALL.map(PromptName::as_str)));
    }
}
