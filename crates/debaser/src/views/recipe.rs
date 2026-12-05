//! The effective recipe with the layer of each value (port of
//! `src/views/recipe.ts`, FR-044), under the v2 key names and layer ids
//! (contracts/recipe-v2.md, FR-002a b).

use serde::Serialize;

use crate::core::json::js_number_string;
use crate::live::term::{Cell, TableOpts, Tone, table, title};
use crate::recipes::resolve::EffectiveRecipe;

/// Where a layer came from, from its id: `base:*` and `project:*` ship with
/// debaser, `repo:<path>@<sha7>` is the project's committed recipe at that
/// upstream commit, and `local` is the override in debaser's directory.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind")]
pub enum LayerSource {
    #[serde(rename = "built-in")]
    BuiltIn,
    #[serde(rename = "repo")]
    Repo { path: String, commit: String },
    #[serde(rename = "local")]
    Local { path: String },
}

/// The source of layer `id`; `local_recipe` is the local recipe's path.
pub fn layer_source(id: &str, local_recipe: &str) -> LayerSource {
    // 0.1.2's /^repo:(.+)@([0-9a-f]+)$/: the last `@` starts the commit.
    if let Some((path, commit)) = id.strip_prefix("repo:").and_then(|rest| rest.rsplit_once('@'))
        && !path.is_empty()
        && !commit.is_empty()
        && commit.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return LayerSource::Repo {
            path: path.into(),
            commit: commit.into(),
        };
    }
    if id == "local" {
        return LayerSource::Local {
            path: local_recipe.into(),
        };
    }
    LayerSource::BuiltIn
}

/// A layer with its source, as the layers line shows it.
fn layer_label(id: &str, source: &LayerSource) -> String {
    match source {
        LayerSource::Repo { path, commit } => format!("repo {path} at upstream {commit}"),
        LayerSource::Local { path } => format!("local {path}"),
        LayerSource::BuiltIn => format!("{id} (built-in)"),
    }
}

/// How [`render`] draws.
pub struct RecipeOpts<'a> {
    pub color: bool,
    /// A line below the table: the untrusted repository recipe.
    pub note: Option<&'a str>,
    pub local_recipe: &'a str,
}

/// A step's command as the table shows it: `{tests}` and the timeout in parentheses.
fn command(run: &[String], tests: Option<&[String]>, timeout: Option<f64>) -> String {
    let mut s = run.join(" ");
    if let Some(tests) = tests {
        s.push_str(&format!(" ({{tests}} = {})", tests.join(" ")));
    }
    if let Some(t) = timeout.filter(|t| *t != 0.0) {
        s.push_str(&format!(" (timeout {}s)", js_number_string(t)));
    }
    s
}

/// The effective recipe with the layer each value came from (FR-044).
pub fn render(r: &EffectiveRecipe, o: &RecipeOpts) -> Vec<String> {
    let from = |key: &str| r.provenance.get(key).unwrap_or_default().to_string();
    let dim = |text: String| Cell::toned(text, Some(Tone::Dim));
    let layers = r
        .layers
        .iter()
        .map(|id| layer_label(id, &layer_source(id, o.local_recipe)))
        .collect::<Vec<_>>()
        .join(" < ");
    let mut lines = vec![
        format!(
            "{} recipe · {}",
            title(o.color),
            if layers.is_empty() { "none" } else { &layers }
        ),
        String::new(),
    ];
    let steps: Vec<Vec<Cell>> = r
        .steps
        .iter()
        .map(|s| {
            vec![
                Cell::plain(s.name.clone()),
                Cell::plain(command(&s.run, s.tests.as_deref(), s.timeout)),
                dim(s.parser.map_or("-", |p| p.as_str()).to_string()),
                dim(from(&format!("steps.{}", s.name))),
            ]
        })
        .collect();
    lines.extend(table(
        &["STEP", "COMMAND", "PARSER", "LAYER"],
        &steps,
        TableOpts::new(o.color),
    ));
    lines.push(String::new());
    let project_layer = from("project");
    let mut pairs: Vec<(String, String, String)> = vec![(
        "project".into(),
        r.project.clone(),
        if project_layer.is_empty() {
            "default".into()
        } else {
            project_layer
        },
    )];
    let mut pair = |key: &str, value: String| pairs.push((key.into(), value, from(key)));
    if let Some(d) = &r.dependencies {
        pair("dependencies.step", d.step.clone());
        if r.provenance.get("dependencies.when_changed").is_some() {
            pair("dependencies.when_changed", d.when_changed.join(", "));
        }
        if let Some(marker) = &d.marker {
            pair("dependencies.marker", marker.clone());
        }
    }
    if let Some(a) = &r.artifact {
        if let Some(path) = &a.path {
            pair("artifact.path", path.clone());
        }
        if let Some(install_to) = &a.install_to {
            pair("artifact.install_to", install_to.clone());
        }
        if let Some(after) = &a.after_install {
            pair(
                "artifact.after_install",
                if after.is_empty() {
                    "none".into()
                } else {
                    after.join(" ")
                },
            );
        }
    }
    if !r.temporary_files.is_empty() {
        pair("temporary_files", r.temporary_files.join(", "));
    }
    for name in r.prompts.keys() {
        pair(&format!("prompts.{}", name.as_str()), "overridden".into());
    }
    let rows: Vec<Vec<Cell>> = pairs
        .into_iter()
        .map(|(k, v, l)| vec![Cell::plain(k), Cell::plain(v), dim(l)])
        .collect();
    lines.extend(table(&["VALUE", "SETTING", "LAYER"], &rows, TableOpts::new(o.color)));
    if let Some(note) = o.note {
        lines.push(String::new());
        lines.push(note.to_string());
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::recipes::format::{Artifact, ParserName, PromptName, Step};
    use crate::recipes::resolve::EffectiveDependencies;

    #[test]
    fn a_layer_id_tells_its_source() {
        assert_eq!(
            layer_source("repo:.debaser/recipe.toml@abc1234", "/d/recipe.toml"),
            LayerSource::Repo {
                path: ".debaser/recipe.toml".into(),
                commit: "abc1234".into()
            }
        );
        assert_eq!(
            layer_source("local", "/d/recipe.toml"),
            LayerSource::Local {
                path: "/d/recipe.toml".into()
            }
        );
        for id in [
            "base:bun-ts",
            "project:tals/corgi",
            "repo:x@ABC",
            "repo:@abc",
            "repo:x@",
        ] {
            assert_eq!(layer_source(id, "/d"), LayerSource::BuiltIn, "{id}");
        }
        assert_eq!(
            serde_json::to_value(layer_source("repo:a@b@0f", "")).unwrap(),
            serde_json::json!({ "kind": "repo", "path": "a@b", "commit": "0f" })
        );
        assert_eq!(
            serde_json::to_value(LayerSource::BuiltIn).unwrap(),
            serde_json::json!({ "kind": "built-in" })
        );
    }

    fn step(name: &str, run: &[&str]) -> Step {
        Step {
            name: name.into(),
            run: run.iter().map(|s| s.to_string()).collect(),
            parser: None,
            timeout: None,
            before: None,
            after: None,
            tests: None,
        }
    }

    #[test]
    fn every_value_is_shown_with_its_layer_in_the_0_1_2_layout() {
        let mut r = EffectiveRecipe {
            base: Some("bun-ts".into()),
            project: "corgi".into(),
            steps: vec![
                Step {
                    parser: Some(ParserName::BunTest),
                    tests: Some(vec!["src".into()]),
                    timeout: Some(1.5),
                    ..step("test", &["bun", "test", "{tests}"])
                },
                step("build", &["bun", "build.ts"]),
            ],
            dependencies: Some(EffectiveDependencies {
                step: "install".into(),
                when_changed: vec!["bun.lock".into(), "package.json".into()],
                marker: Some("node_modules".into()),
            }),
            artifact: Some(Artifact {
                path: Some("dist/x".into()),
                install_to: None,
                after_install: Some(vec![]),
            }),
            temporary_files: vec!["*.tmp".into(), ".cache/**".into()],
            layers: vec!["base:bun-ts".into(), "local".into()],
            ..EffectiveRecipe::default()
        };
        r.prompts.insert(PromptName::Handoff, "x".into());
        for (k, l) in [
            ("steps.test", "base:bun-ts"),
            ("steps.build", "local"),
            ("dependencies.step", "base:bun-ts"),
            ("dependencies.when_changed", "base:bun-ts"),
            ("dependencies.marker", "base:bun-ts"),
            ("artifact.path", "local"),
            ("artifact.after_install", "local"),
            ("temporary_files", "base:bun-ts"),
            ("prompts.handoff", "local"),
        ] {
            r.provenance.set(k, l);
        }
        let shown = render(
            &r,
            &RecipeOpts {
                color: false,
                note: Some("a note"),
                local_recipe: "/d/recipe.toml",
            },
        );
        assert_eq!(
            shown,
            [
                "debaser recipe · base:bun-ts (built-in) < local /d/recipe.toml",
                "",
                "STEP    COMMAND                                           PARSER     LAYER",
                "test    bun test {tests} ({tests} = src) (timeout 1.5s)   bun-test   base:bun-ts",
                "build   bun build.ts                                      -          local",
                "",
                "VALUE                       SETTING                  LAYER",
                "project                     corgi                    default",
                "dependencies.step           install                  base:bun-ts",
                "dependencies.when_changed   bun.lock, package.json   base:bun-ts",
                "dependencies.marker         node_modules             base:bun-ts",
                "artifact.path               dist/x                   local",
                "artifact.after_install      none                     local",
                "temporary_files             *.tmp, .cache/**         base:bun-ts",
                "prompts.handoff             overridden               local",
                "",
                "a note",
            ]
        );
    }

    #[test]
    fn no_layers_show_as_none() {
        let shown = render(
            &EffectiveRecipe::default(),
            &RecipeOpts {
                color: false,
                note: None,
                local_recipe: "",
            },
        );
        assert_eq!(shown[0], "debaser recipe · none");
    }
}
