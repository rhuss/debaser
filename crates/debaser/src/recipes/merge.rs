//! Merging recipe layers into the effective recipe (port of `mergeLayers` in
//! `src/recipes/resolve.ts`, FR-039, FR-039a), under the v2 key names.

use std::path::Path;

use crate::core::errors::{Error, Result};
use crate::recipes::format::{Artifact, PromptOverride};
use crate::recipes::resolve::{EffectiveDependencies, EffectiveRecipe, Layer};

/// Value paths (`steps.test`, `artifact.install_to`, ...) and the layer each
/// value came from, in the order a JavaScript object keeps them: setting a
/// present key keeps its place, a removed key that comes back goes last.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Provenance(Vec<(String, String)>);

impl Provenance {
    /// Records that `path` came from `layer`.
    pub fn set(&mut self, path: impl Into<String>, layer: &str) {
        let path = path.into();
        match self.0.iter_mut().find(|(p, _)| *p == path) {
            Some(entry) => entry.1 = layer.to_string(),
            None => self.0.push((path, layer.to_string())),
        }
    }

    pub fn remove(&mut self, path: &str) {
        self.0.retain(|(p, _)| p != path);
    }

    /// The layer `path` came from.
    pub fn get(&self, path: &str) -> Option<&str> {
        self.0.iter().find(|(p, _)| p == path).map(|(_, l)| l.as_str())
    }

    /// Every path and its layer, in order.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &str)> {
        self.0.iter().map(|(p, l)| (p.as_str(), l.as_str()))
    }
}

/// Merges the present layers, lowest first. Steps merge by name (a known name
/// replaces the step in place, a new one goes where `before` or `after` says,
/// else last), `replace_steps` drops the inherited ones, `[dependencies]` and
/// `[artifact]` merge key by key, and `temporary_files` are combined.
pub fn merge_layers(layers: &[Layer]) -> Result<EffectiveRecipe> {
    let mut out = EffectiveRecipe {
        layers: layers.iter().map(|l| l.id.clone()).collect(),
        ..EffectiveRecipe::default()
    };
    for layer in layers {
        let r = &layer.file;
        let from = layer.id.as_str();
        if let Some(project) = &r.project {
            out.project = project.clone();
            out.provenance.set("project", from);
        }
        if let Some(d) = &r.dependencies {
            let merged = out.dependencies.get_or_insert_with(EffectiveDependencies::default);
            if let Some(step) = &d.step {
                merged.step = step.clone();
                out.provenance.set("dependencies.step", from);
            }
            if let Some(when_changed) = &d.when_changed {
                merged.when_changed = when_changed.clone();
                out.provenance.set("dependencies.when_changed", from);
            }
            if let Some(marker) = &d.marker {
                merged.marker = Some(marker.clone());
                out.provenance.set("dependencies.marker", from);
            }
        }
        if let Some(a) = &r.artifact {
            let merged = out.artifact.get_or_insert_with(Artifact::default);
            if let Some(path) = &a.path {
                merged.path = Some(path.clone());
                out.provenance.set("artifact.path", from);
            }
            if let Some(install_to) = &a.install_to {
                merged.install_to = Some(install_to.clone());
                out.provenance.set("artifact.install_to", from);
            }
            // An empty command in a higher layer switches an inherited one off.
            if let Some(after_install) = &a.after_install {
                merged.after_install = Some(after_install.clone());
                out.provenance.set("artifact.after_install", from);
            }
        }
        if let Some(globs) = &r.temporary_files {
            for g in globs {
                if !out.temporary_files.contains(g) {
                    out.temporary_files.push(g.clone());
                }
            }
            out.provenance.set("temporary_files", from);
        }
        if let Some(prompts) = &r.prompts {
            for (name, over) in prompts.iter() {
                out.prompts.insert(name, prompt_text(over, layer)?);
                out.provenance.set(format!("prompts.{}", name.as_str()), from);
            }
        }
        if r.replace_steps == Some(true) {
            for s in &out.steps {
                out.provenance.remove(&format!("steps.{}", s.name));
            }
            out.steps.clear();
        }
        for step in r.steps.iter().flatten() {
            let mut clean = step.clone();
            clean.before = None;
            clean.after = None;
            if let Some(at) = out.steps.iter().position(|s| s.name == step.name) {
                out.steps[at] = clean;
            } else if let Some(anchor) = step.before.as_ref().or(step.after.as_ref()) {
                let before = step.before.is_some();
                let Some(at) = out.steps.iter().position(|s| &s.name == anchor) else {
                    return Err(Error::msg(format!(
                        "step {} is placed {} {anchor}, which is not among the steps so far",
                        step.name,
                        if before { "before" } else { "after" }
                    )));
                };
                out.steps.insert(if before { at } else { at + 1 }, clean);
            } else {
                out.steps.push(clean);
            }
            out.provenance.set(format!("steps.{}", step.name), from);
        }
    }
    if let Some(d) = &out.dependencies {
        if d.step.is_empty() {
            return Err(Error::msg("the recipe's [dependencies] table names no step"));
        }
        if !out.steps.iter().any(|s| s.name == d.step) {
            return Err(Error::msg(format!(
                "the dependencies step {} is not one of the recipe's steps",
                d.step
            )));
        }
    }
    Ok(out)
}

/// A prompt override's text: inline, or read from its file relative to the
/// layer's recipe file. Only the local layer has files on disk; the repository
/// layer arrives with its files already read (`recipes::trust::repo_layer`).
fn prompt_text(over: &PromptOverride, layer: &Layer) -> Result<String> {
    if let Some(text) = &over.text {
        return Ok(text.clone());
    }
    let file = over.file.as_deref().unwrap_or_default();
    if let Some(base) = &layer.base_dir {
        let path = Path::new(file);
        let path = if path.is_absolute() {
            path.to_path_buf()
        } else {
            crate::core::paths::resolve(base, path)
        };
        if let Ok(text) = std::fs::read_to_string(&path) {
            return Ok(text);
        }
    }
    Err(Error::msg(format!("{}: prompt file {file} does not exist", layer.id)))
}
