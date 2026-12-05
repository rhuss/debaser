//! The recipe format v2: one recipe file as written (contracts/recipe-v2.md "Keys").
//!
//! These types are the single source of the published JSON Schema
//! (`schemas/recipe-2.json`, R12): doc comments become descriptions and the
//! `schemars` attributes add examples, behind the `schema` feature. Deserializing
//! refuses unknown keys; the checks that need more than types (`version` equal to
//! 2, exactly one of `text` and `file`, keys allowed only in some layers) and the
//! error wording live in `recipes::validate`.

use serde::{Deserialize, Serialize};

/// The recipe format version this debaser reads.
pub const VERSION: u64 = 2;

/// Where the recipe schema is published; recipe files name it in a `#:schema` line.
pub const RECIPE_SCHEMA_URL: &str = "https://ro14nd.de/debaser/schemas/recipe-2.json";

/// One recipe file: a built-in base or project recipe, `.debaser/recipe.toml`
/// in the upstream repository, or the local `recipe.toml` in debaser's directory.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct RecipeFile {
    /// The recipe format version; must be 2.
    #[cfg_attr(feature = "schema", schemars(extend("const" = 2), example = 2))]
    pub version: u64,
    /// The base recipe's name, which `base` and `base_recipe` refer to. Built-in base recipes only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(example = &"bun-ts"))]
    pub name: Option<String>,
    /// The upstream repository (`owner/repo`) this project recipe applies to. Built-in project recipes only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(regex(pattern = r"^[\w.-]+/[\w.-]+$"), example = &"tals/corgi"))]
    pub repository: Option<String>,
    /// Files at the upstream tip that select this base recipe automatically. Built-in base recipes only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(example = &examples::DETECT_FILES))]
    pub detect_files: Option<Vec<String>>,
    /// The base recipe this file builds on. Project, repository and local recipes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(example = &"bun-ts"))]
    pub base: Option<String>,
    /// The project's short name used in reports and prompts (default: the repository name).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(example = &"corgi"))]
    pub project: Option<String>,
    /// Drop all inherited steps and use only this file's. Project, repository and local recipes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(example = true))]
    pub replace_steps: Option<bool>,
    /// Globs of files the build leaves behind that are never part of a fix; combined across layers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(example = &examples::TEMPORARY_FILES))]
    pub temporary_files: Option<Vec<String>>,
    /// How dependencies are installed; merged key by key across layers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(example = examples::dependencies()))]
    pub dependencies: Option<Dependencies>,
    /// What the build produces and where it goes; merged key by key across layers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(example = examples::artifact()))]
    pub artifact: Option<Artifact>,
    /// The checks and the build, in order. Steps merge by name: a step with an
    /// inherited name replaces it in place, a new one goes where `before` or `after` says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(example = examples::steps()))]
    pub steps: Option<Vec<Step>>,
    /// Replacements for the harness prompts, by prompt name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(example = examples::prompts()))]
    pub prompts: Option<Prompts>,
}

/// How dependencies are installed.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Dependencies {
    /// The step that installs dependencies; it runs only when needed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(example = &"install"))]
    pub step: Option<String>,
    /// The step runs again when one of these files changed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(example = &examples::WHEN_CHANGED))]
    pub when_changed: Option<Vec<String>>,
    /// The step also runs when this path is missing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(example = &"node_modules"))]
    pub marker: Option<String>,
}

/// What the build produces and where it goes.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Artifact {
    /// Where the build writes the artifact; `{artifact}` in a command stands for it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(example = &"dist/corgi-debaser"))]
    pub path: Option<String>,
    /// Where a successful build installs the artifact.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(example = &"dist/corgi-custom"))]
    pub install_to: Option<String>,
    /// A command (argument array) that runs after the install, for example to
    /// reload a service; `[]` switches an inherited one off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(example = &examples::AFTER_INSTALL))]
    pub after_install: Option<Vec<String>>,
}

/// One check or build step.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Step {
    /// The step's name, unique within the merged recipe; a step with an
    /// inherited name replaces that step in place.
    #[cfg_attr(feature = "schema", schemars(example = &"test"))]
    pub name: String,
    /// The command as an argument array; `{artifact}`, `{root}` and `{tests}` are filled in.
    #[cfg_attr(feature = "schema", schemars(length(min = 1), example = &examples::RUN))]
    pub run: Vec<String>,
    /// How failures are read from the step's log (default `generic`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(example = &"bun-test"))]
    pub parser: Option<ParserName>,
    /// Seconds after which the step fails; a positive number.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("exclusiveMinimum" = 0), example = 600))]
    pub timeout: Option<f64>,
    /// The inherited step this new step goes before (one of `before` and `after`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(example = &"test"))]
    pub before: Option<String>,
    /// The inherited step this new step goes after (one of `before` and `after`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(example = &"typecheck"))]
    pub after: Option<String>,
    /// What `{tests}` stands for on a full run (default: all tests).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(length(min = 1), example = &examples::TESTS))]
    pub tests: Option<Vec<String>>,
}

/// How a step's failures are read from its log.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "kebab-case")]
pub enum ParserName {
    /// `bun test` output: failing tests and their files.
    BunTest,
    /// TypeScript compiler output: files with type errors.
    Tsc,
    /// `cargo test` output: failing tests, and compile errors before them.
    CargoTest,
    /// Any log: paths it mentions.
    Generic,
}

impl ParserName {
    /// Every parser name, in the order of the failure parser registry.
    pub const ALL: [ParserName; 4] = [
        ParserName::BunTest,
        ParserName::Tsc,
        ParserName::CargoTest,
        ParserName::Generic,
    ];

    /// The name as recipes spell it.
    pub fn as_str(self) -> &'static str {
        match self {
            ParserName::BunTest => "bun-test",
            ParserName::Tsc => "tsc",
            ParserName::CargoTest => "cargo-test",
            ParserName::Generic => "generic",
        }
    }
}

/// The harness prompts a recipe can replace.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum PromptName {
    Conflict,
    Check,
    Acceptance,
    RebaseConflict,
    RebaseCheck,
    Handoff,
}

impl PromptName {
    /// Every prompt name, in the order of 0.1.2's `promptNames`.
    pub const ALL: [PromptName; 6] = [
        PromptName::Conflict,
        PromptName::Check,
        PromptName::Acceptance,
        PromptName::RebaseConflict,
        PromptName::RebaseCheck,
        PromptName::Handoff,
    ];

    /// The name as recipes spell it.
    pub fn as_str(self) -> &'static str {
        match self {
            PromptName::Conflict => "conflict",
            PromptName::Check => "check",
            PromptName::Acceptance => "acceptance",
            PromptName::RebaseConflict => "rebase_conflict",
            PromptName::RebaseCheck => "rebase_check",
            PromptName::Handoff => "handoff",
        }
    }

    /// The prompt named `s`.
    pub fn parse(s: &str) -> Option<PromptName> {
        PromptName::ALL.into_iter().find(|p| p.as_str() == s)
    }
}

/// One replaced prompt: exactly one of `text` and `file`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schema", schemars(extend("minProperties" = 1, "maxProperties" = 1)))]
#[serde(deny_unknown_fields)]
pub struct PromptOverride {
    /// The prompt text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(example = &"Resolve the conflict in {files} and keep both changes."))]
    pub text: Option<String>,
    /// A Markdown file with the prompt text, relative to the recipe file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(example = &"prompts/conflict.md"))]
    pub file: Option<String>,
}

/// The replaced prompts, by name.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Prompts {
    /// The prompt for resolving a merge conflict.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(example = examples::prompt_file("conflict")))]
    pub conflict: Option<PromptOverride>,
    /// The prompt for fixing a failing step.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(example = examples::prompt_file("check")))]
    pub check: Option<PromptOverride>,
    /// The prompt for fixing a failing acceptance check.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(example = examples::prompt_file("acceptance")))]
    pub acceptance: Option<PromptOverride>,
    /// The prompt for resolving a conflict while rebasing an own branch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(example = examples::prompt_file("rebase_conflict")))]
    pub rebase_conflict: Option<PromptOverride>,
    /// The prompt for fixing a check that fails on a rebased own branch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(example = examples::prompt_file("rebase_check")))]
    pub rebase_check: Option<PromptOverride>,
    /// The prompt for writing a handoff note when debaser stops.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(example = examples::prompt_file("handoff")))]
    pub handoff: Option<PromptOverride>,
}

impl Prompts {
    /// The override for prompt `name`, when this file has one.
    pub fn get(&self, name: PromptName) -> Option<&PromptOverride> {
        match name {
            PromptName::Conflict => self.conflict.as_ref(),
            PromptName::Check => self.check.as_ref(),
            PromptName::Acceptance => self.acceptance.as_ref(),
            PromptName::RebaseConflict => self.rebase_conflict.as_ref(),
            PromptName::RebaseCheck => self.rebase_check.as_ref(),
            PromptName::Handoff => self.handoff.as_ref(),
        }
    }

    /// The overrides this file sets, in [`PromptName::ALL`] order.
    pub fn iter(&self) -> impl Iterator<Item = (PromptName, &PromptOverride)> {
        PromptName::ALL.into_iter().filter_map(|n| self.get(n).map(|p| (n, p)))
    }
}

/// Example values for the schema (SC-011: every property has one).
#[cfg(feature = "schema")]
mod examples {
    use serde_json::{Value, json};

    pub const DETECT_FILES: [&str; 2] = ["bun.lock", "package.json"];
    pub const TEMPORARY_FILES: [&str; 2] = ["**/*.bun-build", ".cache/**"];
    pub const WHEN_CHANGED: [&str; 2] = ["bun.lock", "package.json"];
    pub const AFTER_INSTALL: [&str; 2] = ["./dist/corgi-custom", "reload"];
    pub const RUN: [&str; 5] = ["bun", "test", "{tests}", "--timeout", "60000"];
    pub const TESTS: [&str; 1] = ["src"];

    pub fn dependencies() -> Value {
        json!({ "step": "install", "when_changed": WHEN_CHANGED, "marker": "node_modules" })
    }
    pub fn artifact() -> Value {
        json!({ "path": "dist/corgi-debaser", "install_to": "dist/corgi-custom", "after_install": AFTER_INSTALL })
    }
    pub fn steps() -> Value {
        json!([
            { "name": "typecheck", "run": ["bun", "typecheck.ts"], "parser": "tsc" },
            { "name": "test", "run": RUN, "parser": "bun-test", "tests": TESTS },
            { "name": "build", "run": ["bun", "build.ts", "--outfile", "{artifact}"] }
        ])
    }
    pub fn prompts() -> Value {
        json!({ "conflict": { "file": "prompts/conflict.md" }, "handoff": { "text": "Write down what you tried." } })
    }
    pub fn prompt_file(name: &str) -> Value {
        json!({ "file": format!("prompts/{name}.md") })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const EXAMPLE: &str = r#"
#:schema https://ro14nd.de/debaser/schemas/recipe-2.json
version = 2
repository = "tals/corgi"
base = "bun-ts"
project = "corgi"

[artifact]
path = "dist/corgi-debaser"
install_to = "dist/corgi-custom"
after_install = ["./dist/corgi-custom", "reload"]

[[steps]]
name = "typecheck"
run = ["bun", "typecheck.ts"]
parser = "tsc"

[[steps]]
name = "native"
run = ["bun", "build.ts", "--native-only"]
before = "test"

[[steps]]
name = "test"
run = ["bun", "test", "{tests}", "--timeout", "60000"]
parser = "bun-test"
tests = ["src"]

[prompts.handoff]
file = "prompts/handoff.md"
"#;

    #[test]
    fn the_contract_example_reads_into_the_recipe_types() {
        let r: RecipeFile = toml::from_str(EXAMPLE).unwrap();
        assert_eq!(r.version, 2);
        assert_eq!(r.repository.as_deref(), Some("tals/corgi"));
        assert_eq!(
            r.artifact.as_ref().unwrap().install_to.as_deref(),
            Some("dist/corgi-custom")
        );
        let steps = r.steps.as_ref().unwrap();
        assert_eq!(steps.len(), 3);
        assert_eq!(steps[0].parser, Some(ParserName::Tsc));
        assert_eq!(steps[1].before.as_deref(), Some("test"));
        assert_eq!(steps[2].tests.as_deref(), Some(&["src".to_string()][..]));
        let prompts = r.prompts.as_ref().unwrap();
        assert_eq!(
            prompts
                .iter()
                .map(|(n, p)| (n.as_str(), p.file.as_deref()))
                .collect::<Vec<_>>(),
            [("handoff", Some("prompts/handoff.md"))]
        );
    }

    #[test]
    fn unknown_keys_and_unknown_names_are_refused() {
        for text in [
            "version = 2\nleftovers = []",
            "version = 2\n[artifact]\noutput = \"x\"",
            "version = 2\n[[steps]]\nname = \"a\"\nrun = [\"a\"]\nparser = \"jest\"",
            "version = 2\n[prompts.review]\ntext = \"x\"",
            "version = 2\n[prompts.check]\nbody = \"x\"",
            "version = 2\n[[steps]]\nname = \"a\"",
        ] {
            assert!(toml::from_str::<RecipeFile>(text).is_err(), "accepted: {text}");
        }
    }

    #[test]
    fn names_are_spelled_as_recipes_write_them() {
        assert_eq!(
            ParserName::ALL.map(ParserName::as_str),
            ["bun-test", "tsc", "cargo-test", "generic"]
        );
        for p in PromptName::ALL {
            assert_eq!(PromptName::parse(p.as_str()), Some(p));
            assert_eq!(
                toml::from_str::<std::collections::BTreeMap<String, PromptName>>(&format!("x = \"{}\"", p.as_str()))
                    .unwrap()["x"],
                p
            );
        }
    }
}

/// Checks on the generated schemas (SC-011), run where the `schema` feature is on
/// (the workspace tests, because xtask turns it on).
#[cfg(all(test, feature = "schema"))]
pub(crate) mod schema_tests {
    use serde_json::Value;

    /// The properties of `schema` (and of its `$defs`) that lack a description
    /// or an example, as `<object>.<property>`. A tag property (`const`) needs neither.
    pub(crate) fn undocumented(schema: &Value) -> Vec<String> {
        let mut missing = Vec::new();
        let mut objects: Vec<(String, &Value)> = vec![("root".into(), schema)];
        if let Some(defs) = schema.get("$defs").and_then(Value::as_object) {
            objects.extend(defs.iter().map(|(name, def)| (name.clone(), def)));
        }
        while let Some((name, object)) = objects.pop() {
            for variant in ["oneOf", "anyOf"].iter().filter_map(|k| object.get(*k)?.as_array()) {
                objects.extend(variant.iter().map(|v| (name.clone(), v)));
            }
            let Some(props) = object.get("properties").and_then(Value::as_object) else {
                continue;
            };
            for (key, prop) in props {
                if prop.get("const").is_some() {
                    continue;
                }
                let has = |k: &str| prop.get(k).is_some_and(|v| v.as_array().is_none_or(|a| !a.is_empty()));
                if !has("description") || !has("examples") {
                    missing.push(format!("{name}.{key}"));
                }
            }
        }
        missing.sort();
        missing
    }

    #[test]
    fn the_check_finds_properties_without_a_description_or_an_example() {
        let schema = serde_json::json!({
            "properties": { "a": { "description": "x", "examples": [1] }, "b": { "description": "x" } },
            "$defs": { "T": { "oneOf": [{ "properties": { "kind": { "const": "t" }, "c": { "examples": [] } } }] } }
        });
        assert_eq!(undocumented(&schema), ["T.c", "root.b"]);
    }

    #[test]
    fn every_recipe_key_has_a_description_and_an_example() {
        let schema = serde_json::to_value(schemars::schema_for!(super::RecipeFile)).unwrap();
        assert_eq!(undocumented(&schema), Vec::<String>::new());
    }
}
