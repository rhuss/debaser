//! The effective recipe: base, built-in project, project repository and local
//! layers, each extending the one below (port of `src/recipes/resolve.ts`;
//! contracts/recipe-v2.md "Where recipes come from" and "Choosing the base").

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::core::errors::{Error, Result};
use crate::core::patchlist::PatchList;
use crate::core::paths::Paths;
use crate::recipes::builtin;
use crate::recipes::format::{Artifact, PromptName, RecipeFile, Step};
use crate::recipes::merge::{Provenance, merge_layers};
use crate::recipes::validate::{LayerKind, parse_recipe};

/// One present layer: its id (as provenance names it), its recipe as written,
/// and the directory its `prompts.<name>.file` paths are relative to (the local
/// layer only; the repository layer's files are read from git before merging).
#[derive(Debug, Clone, PartialEq)]
pub struct Layer {
    pub id: String,
    pub file: RecipeFile,
    pub base_dir: Option<PathBuf>,
}

/// The merged `[dependencies]` table.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EffectiveDependencies {
    /// The step that installs dependencies.
    pub step: String,
    pub when_changed: Vec<String>,
    pub marker: Option<String>,
}

/// The merged result of every layer, plus the layer each value came from.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct EffectiveRecipe {
    /// The base recipe at the bottom, e.g. `bun-ts`.
    pub base: Option<String>,
    /// The project's short name.
    pub project: String,
    pub steps: Vec<Step>,
    pub dependencies: Option<EffectiveDependencies>,
    pub artifact: Option<Artifact>,
    /// Globs of temporary files the build leaves, never committed with a fix.
    pub temporary_files: Vec<String>,
    /// Prompt overrides, resolved to their text.
    pub prompts: BTreeMap<PromptName, String>,
    pub provenance: Provenance,
    /// The layers present, lowest first.
    pub layers: Vec<String>,
}

impl EffectiveRecipe {
    /// The command to run after installing the artifact, or `None`: an empty
    /// `after_install` switches an inherited one off (0.1.2's `afterBuildOf`).
    pub fn after_install(&self) -> Option<&[String]> {
        self.artifact
            .as_ref()
            .and_then(|a| a.after_install.as_deref())
            .filter(|c| !c.is_empty())
    }
}

/// What the resolver reads (port of `ResolveInput`).
pub struct ResolveInput<'a> {
    pub patch_list: &'a PatchList,
    /// debaser's directory, holding the local `recipe.toml`.
    pub dir: &'a Path,
    /// A tree holding the project's files, for base detection when `exists` is not given.
    pub checkout: &'a Path,
    /// The project repository's layer, once read and trusted.
    pub repo_layer: Option<Layer>,
    /// Whether a file exists at the upstream tip, for detection without a checkout of it.
    pub exists: Option<&'a dyn Fn(&str) -> bool>,
}

/// The layer of the built-in base recipe `name`.
pub fn base_layer(name: &str) -> Option<Result<Layer>> {
    let text = builtin::base(name)?;
    Some(
        parse_recipe(text, &format!("{name} recipe"), LayerKind::Base).map(|file| Layer {
            id: format!("base:{name}"),
            file,
            base_dir: None,
        }),
    )
}

/// The effective recipe (FR-039 to FR-039b under the v2 names).
pub fn resolve_recipe(input: &ResolveInput) -> Result<EffectiveRecipe> {
    let repo = &input.patch_list.upstream.repo;
    let mut upper: Vec<Layer> = Vec::new();
    if let Some((_, text)) = builtin::project(repo) {
        upper.push(Layer {
            id: format!("project:{repo}"),
            file: parse_recipe(text, &format!("{repo} recipe"), LayerKind::Project)?,
            base_dir: None,
        });
    }
    if let Some(layer) = &input.repo_layer {
        upper.push(layer.clone());
    }
    let local = Paths::new(input.dir).local_recipe();
    if local.exists() {
        let text = std::fs::read_to_string(&local)?;
        upper.push(Layer {
            id: "local".into(),
            file: parse_recipe(&text, &local.display().to_string(), LayerKind::Local)?,
            base_dir: Some(input.dir.to_path_buf()),
        });
    }
    let base = choose_base(input, &upper)?;
    let mut layers = Vec::new();
    if let Some(name) = &base {
        layers.push(base_layer(name).expect("a chosen base recipe exists")?);
    }
    layers.extend(upper);
    let mut merged = merge_layers(&layers)?;
    merged.base = base;
    if merged.project.is_empty() {
        merged.project = repo.split('/').nth(1).unwrap_or(repo).to_string();
    }
    if merged.steps.is_empty() {
        return Err(Error::msg("the recipe has no steps"));
    }
    Ok(merged)
}

/// The base recipe: `base_recipe` in the patch list, else `base` in the highest
/// layer that sets it, else the one base recipe whose `detect_files` exist; none
/// when nothing matches but another layer exists.
fn choose_base(input: &ResolveInput, upper: &[Layer]) -> Result<Option<String>> {
    let known = builtin::base_names();
    let chosen = input
        .patch_list
        .base_recipe
        .clone()
        .or_else(|| upper.iter().rev().find_map(|l| l.file.base.clone()));
    if let Some(name) = chosen {
        if builtin::base(&name).is_none() {
            return Err(Error::msg(format!(
                "no base recipe named {name}; debaser has {}",
                known.join(", ")
            )));
        }
        return Ok(Some(name));
    }
    let on_disk = |path: &str| input.checkout.join(path).exists();
    let has: &dyn Fn(&str) -> bool = input.exists.unwrap_or(&on_disk);
    let mut matching = Vec::new();
    for name in &known {
        let layer = base_layer(name).expect("a listed base recipe exists")?;
        if layer.file.detect_files.iter().flatten().any(|f| has(f)) {
            matching.push(*name);
        }
    }
    match matching.as_slice() {
        [one] => Ok(Some(one.to_string())),
        [] if !upper.is_empty() => Ok(None),
        [] => Err(Error::explained(
            format!("no recipe matches this project; debaser has {}", known.join(", ")),
            vec!["  name one with \"base_recipe\" in the patch list, or write a local recipe.toml beside it".into()],
        )),
        several => Err(Error::msg(format!(
            "several base recipes match this project: {}; name one with \"base_recipe\" in the patch list",
            several.join(", ")
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::patchlist::{Upstream, create};

    /// A fresh directory with `files`, removed on drop.
    struct Scratch(PathBuf);
    impl Scratch {
        fn new(files: &[(&str, &str)]) -> Scratch {
            static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
            let n = N.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let d = std::env::temp_dir().join(format!("debaser-recipe-{}-{n}", std::process::id()));
            let _ = std::fs::remove_dir_all(&d);
            std::fs::create_dir_all(&d).unwrap();
            for (path, text) in files {
                std::fs::write(d.join(path), text).unwrap();
            }
            Scratch(d)
        }
    }
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn list(repo: &str, base_recipe: Option<&str>) -> PatchList {
        let mut l = create(Upstream {
            repo: repo.into(),
            remote: "upstream".into(),
            branch: "main".into(),
            pin: None,
        });
        l.base_recipe = base_recipe.map(String::from);
        l
    }

    #[derive(Default)]
    struct Opts<'a> {
        repo: Option<&'a str>,
        base_recipe: Option<&'a str>,
        local: Option<&'a str>,
    }

    fn resolve(checkout: &Scratch, o: Opts) -> Result<EffectiveRecipe> {
        let dir = Scratch::new(&[]);
        if let Some(text) = o.local {
            std::fs::write(dir.0.join("recipe.toml"), text).unwrap();
        }
        let l = list(o.repo.unwrap_or("acme/widget"), o.base_recipe);
        resolve_recipe(&ResolveInput {
            patch_list: &l,
            dir: &dir.0,
            checkout: &checkout.0,
            repo_layer: None,
            exists: None,
        })
    }

    fn names(r: &EffectiveRecipe) -> Vec<&str> {
        r.steps.iter().map(|s| s.name.as_str()).collect()
    }

    fn layer(id: &str, text: &str) -> Layer {
        let kind = if id == "local" {
            LayerKind::Local
        } else {
            LayerKind::Base
        };
        Layer {
            id: id.into(),
            file: parse_recipe(text, id, kind).unwrap(),
            base_dir: None,
        }
    }

    fn message(r: Result<EffectiveRecipe>) -> String {
        r.unwrap_err().to_string()
    }

    #[test]
    fn the_base_recipe_is_detected_from_the_project_s_files_and_several_matches_stop() {
        let base = |files: &[(&str, &str)]| resolve(&Scratch::new(files), Opts::default());
        assert_eq!(base(&[("bun.lock", "")]).unwrap().base.as_deref(), Some("bun-ts"));
        assert_eq!(base(&[("bun.lockb", "")]).unwrap().base.as_deref(), Some("bun-ts"));
        assert_eq!(base(&[("Cargo.toml", "")]).unwrap().base.as_deref(), Some("rust-cargo"));
        assert_eq!(
            message(base(&[("bun.lock", ""), ("Cargo.toml", "")])),
            "several base recipes match this project: bun-ts, rust-cargo; name one with \"base_recipe\" in the patch list"
        );
        let none = base(&[("README.md", "")]).unwrap_err();
        assert_eq!(
            none.to_string(),
            "no recipe matches this project; debaser has bun-ts, rust-cargo"
        );
        assert_eq!(
            none.lines(),
            ["  name one with \"base_recipe\" in the patch list, or write a local recipe.toml beside it"]
        );
    }

    #[test]
    fn base_recipe_wins_over_base_which_wins_over_detection() {
        let checkout = Scratch::new(&[("bun.lock", "")]);
        let base = |o: Opts| resolve(&checkout, o).map(|r| r.base.unwrap());
        assert_eq!(
            base(Opts {
                base_recipe: Some("rust-cargo"),
                ..Opts::default()
            })
            .unwrap(),
            "rust-cargo"
        );
        assert_eq!(
            base(Opts {
                local: Some("version = 2\nbase = \"rust-cargo\"\n"),
                ..Opts::default()
            })
            .unwrap(),
            "rust-cargo"
        );
        assert_eq!(
            base(Opts {
                base_recipe: Some("bun-ts"),
                local: Some("version = 2\nbase = \"rust-cargo\"\n"),
                ..Opts::default()
            })
            .unwrap(),
            "bun-ts"
        );
        assert_eq!(
            base(Opts {
                base_recipe: Some("nope"),
                ..Opts::default()
            })
            .unwrap_err()
            .to_string(),
            "no base recipe named nope; debaser has bun-ts, rust-cargo"
        );
    }

    #[test]
    fn steps_merge_by_name_before_and_after_place_new_ones_and_replace_steps_drops_the_inherited_list() {
        let base = layer(
            "base:x",
            "version = 2\n[[steps]]\nname = \"a\"\nrun = [\"a\"]\n[[steps]]\nname = \"b\"\nrun = [\"b\"]\n[[steps]]\nname = \"c\"\nrun = [\"c\"]\n",
        );
        let merged = merge_layers(&[
            base.clone(),
            layer(
                "local",
                "version = 2\n[[steps]]\nname = \"b\"\nrun = [\"B\"]\n[[steps]]\nname = \"x\"\nrun = [\"x\"]\nbefore = \"b\"\n[[steps]]\nname = \"y\"\nrun = [\"y\"]\nafter = \"c\"\n[[steps]]\nname = \"z\"\nrun = [\"z\"]\n",
            ),
        ])
        .unwrap();
        assert_eq!(names(&merged), ["a", "x", "b", "c", "y", "z"]);
        assert_eq!(merged.steps.iter().find(|s| s.name == "b").unwrap().run, ["B"]);
        assert_eq!(merged.provenance.get("steps.b"), Some("local"));
        assert_eq!(merged.provenance.get("steps.a"), Some("base:x"));
        let replaced = merge_layers(&[
            base.clone(),
            layer(
                "local",
                "version = 2\nreplace_steps = true\n[[steps]]\nname = \"only\"\nrun = [\"o\"]\n",
            ),
        ])
        .unwrap();
        assert_eq!(names(&replaced), ["only"]);
        assert_eq!(replaced.provenance.get("steps.a"), None);
        assert_eq!(
            merge_layers(&[
                base,
                layer(
                    "local",
                    "version = 2\n[[steps]]\nname = \"q\"\nrun = [\"q\"]\nbefore = \"missing\"\n"
                )
            ])
            .unwrap_err()
            .to_string(),
            "step q is placed before missing, which is not among the steps so far"
        );
    }

    #[test]
    fn a_step_s_tests_scope_must_be_a_non_empty_list_of_strings() {
        let base = layer("base:x", "version = 2\n[[steps]]\nname = \"t\"\nrun = [\"t\"]\n");
        let top = |text: &str| parse_recipe(text, "recipe.toml", LayerKind::Local);
        let merged = merge_layers(&[
            base,
            layer(
                "local",
                "version = 2\n[[steps]]\nname = \"t\"\nrun = [\"t\", \"{tests}\"]\ntests = [\"src\"]\n",
            ),
        ])
        .unwrap();
        assert_eq!(merged.steps[0].tests.as_deref(), Some(&["src".to_string()][..]));
        for bad in ["tests = \"src\"", "tests = []"] {
            let err = top(&format!("version = 2\n[[steps]]\nname = \"t\"\nrun = [\"t\"]\n{bad}\n")).unwrap_err();
            assert!(err.to_string().contains("steps[0].tests"), "{err}");
        }
    }

    #[test]
    fn a_higher_layer_s_scalar_and_table_values_override_the_lower_ones_and_provenance_names_each_layer() {
        let r = resolve(
            &Scratch::new(&[("Cargo.toml", "")]),
            Opts {
                repo: Some("rtk-ai/rtk"),
                local: Some("version = 2\n[artifact]\ninstall_to = \"bin/rtk\"\n"),
                ..Opts::default()
            },
        )
        .unwrap();
        let artifact = r.artifact.as_ref().unwrap();
        assert_eq!(artifact.path.as_deref(), Some("target/release/rtk"));
        assert_eq!(artifact.install_to.as_deref(), Some("bin/rtk"));
        assert_eq!(r.provenance.get("artifact.path"), Some("project:rtk-ai/rtk"));
        assert_eq!(r.provenance.get("artifact.install_to"), Some("local"));
        assert_eq!(r.provenance.get("dependencies.step"), Some("base:rust-cargo"));
        assert_eq!(r.layers, ["base:rust-cargo", "project:rtk-ai/rtk", "local"]);
    }

    #[test]
    fn base_in_the_highest_layer_that_sets_it_wins() {
        // 0.1.2 refused `extends` above the lowest layer; v2's `base` may appear in any layer.
        let r = resolve(
            &Scratch::new(&[("Cargo.toml", "")]),
            Opts {
                repo: Some("rtk-ai/rtk"),
                local: Some("version = 2\nbase = \"bun-ts\"\n"),
                ..Opts::default()
            },
        )
        .unwrap();
        assert_eq!(r.base.as_deref(), Some("bun-ts"));
        assert_eq!(r.layers, ["base:bun-ts", "project:rtk-ai/rtk", "local"]);
        // rtk's fmt and clippy go before bun-ts's test.
        assert_eq!(names(&r), ["install", "typecheck", "fmt", "clippy", "test"]);
    }

    #[test]
    fn the_built_in_project_recipes_resolve_to_the_pilots_step_orders() {
        let empty = Scratch::new(&[]);
        let rtk = resolve(
            &empty,
            Opts {
                repo: Some("rtk-ai/rtk"),
                ..Opts::default()
            },
        )
        .unwrap();
        assert_eq!(rtk.base.as_deref(), Some("rust-cargo"));
        assert_eq!(names(&rtk), ["fetch", "fmt", "clippy", "test", "build"]);
        assert_eq!(
            rtk.steps
                .iter()
                .find(|s| s.name == "test")
                .unwrap()
                .parser
                .unwrap()
                .as_str(),
            "cargo-test"
        );
        let artifact = rtk.artifact.as_ref().unwrap();
        assert_eq!(
            (
                artifact.path.as_deref(),
                artifact.install_to.as_deref(),
                artifact.after_install.as_ref()
            ),
            (Some("target/release/rtk"), Some("dist/rtk-custom"), None)
        );
        assert_eq!(
            rtk.dependencies,
            Some(EffectiveDependencies {
                step: "fetch".into(),
                when_changed: vec!["Cargo.lock".into(), "Cargo.toml".into()],
                marker: None,
            })
        );
        let corgi = resolve(
            &empty,
            Opts {
                repo: Some("tals/corgi"),
                ..Opts::default()
            },
        )
        .unwrap();
        assert_eq!(corgi.base.as_deref(), Some("bun-ts"));
        assert_eq!(names(&corgi), ["install", "typecheck", "native", "test", "build"]);
        assert_eq!(
            corgi.steps.iter().find(|s| s.name == "typecheck").unwrap().run,
            ["bun", "typecheck.ts"]
        );
        // corgi's unit tests need a longer per-test timeout than bun's default.
        // Only the unit tests in src/ on a full run: the end-to-end tests in tests/ need a built test binary.
        let test = corgi.steps.iter().find(|s| s.name == "test").unwrap();
        assert_eq!(test.run, ["bun", "test", "{tests}", "--timeout", "60000"]);
        assert_eq!(test.parser.unwrap().as_str(), "bun-test");
        assert_eq!(test.tests.as_deref(), Some(&["src".to_string()][..]));
        assert_eq!(
            corgi.steps.iter().find(|s| s.name == "build").unwrap().run,
            ["bun", "build.ts", "--outfile", "{artifact}"]
        );
        assert_eq!(
            corgi.artifact.as_ref().unwrap().install_to.as_deref(),
            Some("dist/corgi-custom")
        );
        assert_eq!(
            corgi.after_install(),
            Some(&["./dist/corgi-custom".to_string(), "reload".to_string()][..])
        );
        assert_eq!(corgi.project, "corgi");
        assert_eq!(
            resolve(&Scratch::new(&[("bun.lock", "")]), Opts::default())
                .unwrap()
                .project,
            "widget"
        );
    }

    #[test]
    fn a_toml_syntax_error_and_an_unknown_key_are_refused_naming_the_file_and_key() {
        let checkout = Scratch::new(&[("bun.lock", "")]);
        let local = |text: &'static str| {
            message(resolve(
                &checkout,
                Opts {
                    local: Some(text),
                    ..Opts::default()
                },
            ))
        };
        let syntax = local("version = 2\nsteps = [");
        assert!(syntax.contains("recipe.toml:2:10: "), "{syntax}");
        assert!(local("steps_replace = true\n").ends_with("recipe.toml uses the recipe format of debaser 0.1.x"));
        assert!(
            local("version = 2\n[[steps]]\nname = \"a\"\nrun = [\"a\"]\ncolour = \"red\"\n")
                .ends_with("recipe.toml:5:1: unknown key steps[0].colour")
        );
        assert_eq!(
            parse_recipe("version = 2\n[artifact]\npath = 3\n", "x.toml", LayerKind::Local)
                .unwrap_err()
                .to_string(),
            "x.toml:3:8: artifact.path must be a string"
        );
        assert_eq!(
            parse_recipe(
                "version = 2\n[[steps]]\nname = \"t\"\nrun = [\"t\"]\nparser = \"bun-tset\"\n",
                "x.toml",
                LayerKind::Local
            )
            .unwrap_err()
            .to_string(),
            "x.toml:5:10: steps[0].parser must be one of bun-test, tsc, cargo-test, generic"
        );
    }

    #[test]
    fn a_local_recipe_alone_is_a_recipe_and_no_base_is_needed_then() {
        let r = resolve(
            &Scratch::new(&[]),
            Opts {
                local: Some("version = 2\nreplace_steps = true\n[[steps]]\nname = \"t\"\nrun = [\"true\"]\n"),
                ..Opts::default()
            },
        )
        .unwrap();
        assert_eq!(r.base, None);
        assert_eq!(names(&r), ["t"]);
    }

    #[test]
    fn a_higher_layer_s_dependencies_keys_merge_one_by_one_over_the_lower_layer_s() {
        let r = resolve(
            &Scratch::new(&[("bun.lock", "")]),
            Opts {
                local: Some("version = 2\n[dependencies]\nmarker = \".installed\"\n"),
                ..Opts::default()
            },
        )
        .unwrap();
        assert_eq!(
            r.dependencies,
            Some(EffectiveDependencies {
                step: "install".into(),
                when_changed: vec!["bun.lock".into(), "package.json".into()],
                marker: Some(".installed".into()),
            })
        );
        assert_eq!(r.provenance.get("dependencies.marker"), Some("local"));
        assert_eq!(r.provenance.get("dependencies.when_changed"), Some("base:bun-ts"));
    }

    #[test]
    fn an_empty_after_install_in_a_higher_layer_clears_the_inherited_command() {
        let empty = Scratch::new(&[]);
        let corgi = |local: &'static str| {
            resolve(
                &empty,
                Opts {
                    repo: Some("tals/corgi"),
                    local: Some(local),
                    ..Opts::default()
                },
            )
        };
        let cleared = corgi("version = 2\n[artifact]\nafter_install = []\n").unwrap();
        assert_eq!(cleared.artifact.as_ref().unwrap().after_install, Some(vec![]));
        assert_eq!(cleared.after_install(), None);
        assert_eq!(cleared.provenance.get("artifact.after_install"), Some("local"));
        assert!(
            message(corgi("version = 2\n[artifact]\nafter_install = \"x\"\n"))
                .ends_with("artifact.after_install must be an array of strings")
        );
        assert!(
            message(corgi("version = 2\n[artifact]\nafter_install = [1]\n"))
                .ends_with("artifact.after_install must be an array of strings")
        );
    }

    #[test]
    fn temporary_files_are_combined_across_layers() {
        let r = resolve(
            &Scratch::new(&[("bun.lock", "")]),
            Opts {
                local: Some("version = 2\ntemporary_files = [\"*.tmp\", \".cache/**\"]\n"),
                repo: Some("tals/corgi"),
                ..Opts::default()
            },
        )
        .unwrap();
        assert_eq!(r.temporary_files, ["*.tmp", ".cache/**"]);
        assert_eq!(r.provenance.get("temporary_files"), Some("local"));
    }

    #[test]
    fn a_prompt_file_is_read_relative_to_the_local_recipe() {
        let dir = Scratch::new(&[("check.md", "Fix {step}.\n")]);
        std::fs::write(
            dir.0.join("recipe.toml"),
            "version = 2\nbase = \"bun-ts\"\n[prompts.check]\nfile = \"check.md\"\n[prompts.handoff]\ntext = \"Write it down.\"\n",
        )
        .unwrap();
        let l = list("acme/widget", None);
        let input = ResolveInput {
            patch_list: &l,
            dir: &dir.0,
            checkout: &dir.0,
            repo_layer: None,
            exists: None,
        };
        let r = resolve_recipe(&input).unwrap();
        assert_eq!(r.prompts[&PromptName::Check], "Fix {step}.\n");
        assert_eq!(r.prompts[&PromptName::Handoff], "Write it down.");
        assert_eq!(r.provenance.get("prompts.check"), Some("local"));
        std::fs::remove_file(dir.0.join("check.md")).unwrap();
        assert_eq!(
            resolve_recipe(&input).unwrap_err().to_string(),
            "local: prompt file check.md does not exist"
        );
    }

    #[test]
    fn detection_can_ask_about_files_at_the_upstream_tip() {
        let l = list("acme/widget", None);
        let dir = Scratch::new(&[]);
        let at_tip = |path: &str| path == "Cargo.toml";
        let r = resolve_recipe(&ResolveInput {
            patch_list: &l,
            dir: &dir.0,
            checkout: &dir.0,
            repo_layer: None,
            exists: Some(&at_tip),
        })
        .unwrap();
        assert_eq!(r.base.as_deref(), Some("rust-cargo"));
    }

    #[test]
    fn a_dependencies_step_must_be_one_of_the_steps() {
        let base = layer("base:x", "version = 2\n[[steps]]\nname = \"t\"\nrun = [\"t\"]\n");
        let err = |text: &str| {
            merge_layers(&[base.clone(), layer("local", text)])
                .unwrap_err()
                .to_string()
        };
        assert_eq!(
            err("version = 2\n[dependencies]\nmarker = \"x\"\n"),
            "the recipe's [dependencies] table names no step"
        );
        assert_eq!(
            err("version = 2\n[dependencies]\nstep = \"install\"\n"),
            "the dependencies step install is not one of the recipe's steps"
        );
    }
}
