//! `debaser recipe` (port of `src/cli/commands/recipe.ts`, FR-044): the
//! effective recipe and the layer of each value, plain or as JSON under the v2
//! names (contracts/recipe-v2.md, FR-002a b); and `debaser recipe schema`
//! (FR-029), which prints the recipe schema and needs nothing else.

use serde_json::{Map, Value, json};

use crate::cli::args::Options;
use crate::cli::outcome::Outcome;
use crate::core::context::Context;
use crate::core::errors::{Exit, Result};
use crate::core::json::JsNumber;
use crate::core::paths::Paths;
use crate::core::tree::config_info;
use crate::git::git::rev_parse;
use crate::recipes::load::load_recipe;
use crate::recipes::resolve::EffectiveRecipe;
use crate::recipes::trust::{REPO_RECIPE_PATH, load_trust, read_repo_recipe};
use crate::views::recipe::{RecipeOpts, layer_source, render};

/// The published recipe schema, embedded at build time (`cargo xtask schema`
/// writes it). `debaser recipe schema` prints it byte for byte (it ends in a
/// newline), so `debaser recipe schema > recipe-2.json` reproduces the file.
pub const SCHEMA: &str = include_str!("../../../../../schemas/recipe-2.json");

pub fn run(ctx: &mut Context, _o: &Options) -> Result<Outcome> {
    let list = ctx.list_of()?.clone();
    let tip = rev_parse(
        &ctx.repo,
        &format!("refs/remotes/{}/{}", ctx.upstream_remote()?, list.upstream.branch),
    );
    // Read only: an untrusted project recipe is shown as such, never asked about.
    let r = load_recipe(ctx, tip.as_deref(), true)?.clone();
    let repo = match &tip {
        Some(tip) => read_repo_recipe(&ctx.repo, tip)?,
        None => None,
    };
    let untrusted = repo.as_ref().is_some_and(|found| {
        load_trust(&ctx.dir)
            .trusted
            .get(&list.upstream.repo)
            .is_none_or(|t| t.sha256 != found.sha256)
    });
    let local_recipe = Paths::new(&ctx.dir).local_recipe().display().to_string();
    let note = untrusted.then(|| {
        let tip = tip.as_deref().unwrap_or_default();
        format!(
            "{REPO_RECIPE_PATH} at {} is not trusted and not used; `debaser trust` reviews it",
            &tip[..tip.len().min(7)]
        )
    });
    let lines = render(
        &r,
        &RecipeOpts {
            color: ctx.color,
            note: note.as_deref(),
            local_recipe: &local_recipe,
        },
    );
    let config = config_info(ctx, ctx.snapshot()?)?;
    let mut doc = json!({ "config": config });
    doc.as_object_mut()
        .expect("an object")
        .extend(recipe_json(&r, &local_recipe, untrusted));
    Ok(Outcome {
        json: Some(doc),
        ..Outcome::new(Exit::Ok, lines)
    })
}

/// The recipe part of `recipe --json`: 0.1.2's structure under the v2 names
/// (contracts/recipe-v2.md, "`debaser recipe` and `debaser recipe --json`").
fn recipe_json(r: &EffectiveRecipe, local_recipe: &str, untrusted: bool) -> Map<String, Value> {
    let layer_sources: Map<String, Value> = r
        .layers
        .iter()
        .map(|id| (id.clone(), json!(layer_source(id, local_recipe))))
        .collect();
    let steps: Vec<Value> = r
        .steps
        .iter()
        .map(|s| {
            let mut step = Map::new();
            step.insert("name".into(), json!(s.name));
            step.insert("run".into(), json!(s.run));
            if let Some(p) = s.parser {
                step.insert("parser".into(), json!(p.as_str()));
            }
            if let Some(t) = s.timeout {
                step.insert("timeout".into(), json!(JsNumber(t)));
            }
            if let Some(b) = &s.before {
                step.insert("before".into(), json!(b));
            }
            if let Some(a) = &s.after {
                step.insert("after".into(), json!(a));
            }
            if let Some(t) = &s.tests {
                step.insert("tests".into(), json!(t));
            }
            step.insert("layer".into(), json!(r.provenance.get(&format!("steps.{}", s.name))));
            Value::Object(step)
        })
        .collect();
    let dependencies = r.dependencies.as_ref().map(|d| {
        let mut m = Map::new();
        m.insert("step".into(), json!(d.step));
        if r.provenance.get("dependencies.when_changed").is_some() {
            m.insert("whenChanged".into(), json!(d.when_changed));
        }
        if let Some(marker) = &d.marker {
            m.insert("marker".into(), json!(marker));
        }
        Value::Object(m)
    });
    let artifact = r.artifact.as_ref().map(|a| {
        let mut m = Map::new();
        if let Some(p) = &a.path {
            m.insert("path".into(), json!(p));
        }
        if let Some(i) = &a.install_to {
            m.insert("installTo".into(), json!(i));
        }
        if let Some(c) = &a.after_install {
            m.insert("afterInstall".into(), json!(c));
        }
        Value::Object(m)
    });
    let prompts: Map<String, Value> = r
        .prompts
        .keys()
        .map(|name| {
            let key = format!("prompts.{}", name.as_str());
            (name.as_str().to_string(), json!(r.provenance.get(&key)))
        })
        .collect();
    let provenance: Map<String, Value> = r.provenance.iter().map(|(k, l)| (k.to_string(), json!(l))).collect();
    let mut out = Map::new();
    out.insert("layers".into(), json!(r.layers));
    out.insert("layerSources".into(), Value::Object(layer_sources));
    out.insert("base".into(), json!(r.base));
    out.insert("project".into(), json!(r.project));
    out.insert("steps".into(), Value::Array(steps));
    out.insert("dependencies".into(), dependencies.unwrap_or(Value::Null));
    out.insert("artifact".into(), artifact.unwrap_or(Value::Null));
    out.insert("temporaryFiles".into(), json!(r.temporary_files));
    out.insert("prompts".into(), Value::Object(prompts));
    out.insert("provenance".into(), Value::Object(provenance));
    out.insert(
        "untrustedRepoRecipe".into(),
        if untrusted {
            json!(REPO_RECIPE_PATH)
        } else {
            Value::Null
        },
    );
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::recipes::format::{Artifact, ParserName, PromptName, Step};
    use crate::recipes::resolve::EffectiveDependencies;

    #[test]
    fn the_embedded_schema_is_the_published_one() {
        let v: Value = serde_json::from_str(SCHEMA).unwrap();
        assert_eq!(v["$id"], crate::recipes::format::RECIPE_SCHEMA_URL);
        assert!(SCHEMA.ends_with("}\n") && !SCHEMA.ends_with("\n\n"));
    }

    #[cfg(feature = "schema")]
    #[test]
    fn the_embedded_schema_is_the_generated_one() {
        assert_eq!(SCHEMA, crate::schemas::text(&crate::schemas::recipe()));
    }

    #[test]
    fn the_json_uses_the_v2_names_in_0_1_2_s_order() {
        let mut r = EffectiveRecipe {
            base: Some("bun-ts".into()),
            project: "corgi".into(),
            steps: vec![Step {
                name: "test".into(),
                run: vec!["bun".into(), "test".into()],
                parser: Some(ParserName::BunTest),
                timeout: Some(600.0),
                before: None,
                after: Some("typecheck".into()),
                tests: Some(vec!["src".into()]),
            }],
            dependencies: Some(EffectiveDependencies {
                step: "install".into(),
                when_changed: vec![],
                marker: Some("node_modules".into()),
            }),
            artifact: Some(Artifact {
                path: Some("dist/x".into()),
                install_to: Some("dist/y".into()),
                after_install: Some(vec!["./dist/y".into(), "reload".into()]),
            }),
            temporary_files: vec!["*.tmp".into()],
            layers: vec!["base:bun-ts".into(), "repo:.debaser/recipe.toml@abc1234".into()],
            ..EffectiveRecipe::default()
        };
        r.prompts.insert(PromptName::Check, "x".into());
        for (k, l) in [
            ("steps.test", "base:bun-ts"),
            ("dependencies.step", "base:bun-ts"),
            ("artifact.install_to", "repo:.debaser/recipe.toml@abc1234"),
            ("prompts.check", "base:bun-ts"),
        ] {
            r.provenance.set(k, l);
        }
        let got = Value::Object(recipe_json(&r, "/d/recipe.toml", true));
        assert_eq!(
            crate::core::json::value_to_pretty(&got),
            crate::core::json::value_to_pretty(&json!({
                "layers": ["base:bun-ts", "repo:.debaser/recipe.toml@abc1234"],
                "layerSources": {
                    "base:bun-ts": { "kind": "built-in" },
                    "repo:.debaser/recipe.toml@abc1234": { "kind": "repo", "path": ".debaser/recipe.toml", "commit": "abc1234" }
                },
                "base": "bun-ts",
                "project": "corgi",
                "steps": [{ "name": "test", "run": ["bun", "test"], "parser": "bun-test", "timeout": 600,
                            "after": "typecheck", "tests": ["src"], "layer": "base:bun-ts" }],
                "dependencies": { "step": "install", "marker": "node_modules" },
                "artifact": { "path": "dist/x", "installTo": "dist/y", "afterInstall": ["./dist/y", "reload"] },
                "temporaryFiles": ["*.tmp"],
                "prompts": { "check": "base:bun-ts" },
                "provenance": {
                    "steps.test": "base:bun-ts",
                    "dependencies.step": "base:bun-ts",
                    "artifact.install_to": "repo:.debaser/recipe.toml@abc1234",
                    "prompts.check": "base:bun-ts"
                },
                "untrustedRepoRecipe": ".debaser/recipe.toml"
            }))
        );
        assert!(crate::core::json::value_to_pretty(&got).contains("\"timeout\": 600,"));
    }
}
