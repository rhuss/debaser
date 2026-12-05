//! The built-in recipes, embedded in the binary (FR-041, R21; port of
//! `src/recipes/builtin/index.ts`). A file is a base recipe when it sets `name`
//! and a project recipe when it sets `repository`, so the registry names no
//! project itself.

use std::sync::OnceLock;

use serde::Deserialize;

/// Every built-in recipe file by file name, sorted.
pub const FILES: [(&str, &str); 4] = [
    ("bun-ts.toml", include_str!("bun-ts.toml")),
    ("rtk-ai-rtk.toml", include_str!("rtk-ai-rtk.toml")),
    ("rust-cargo.toml", include_str!("rust-cargo.toml")),
    ("tals-corgi.toml", include_str!("tals-corgi.toml")),
];

/// The two keys that say what a built-in file is; the rest is read by the resolver.
#[derive(Deserialize)]
struct Header {
    name: Option<String>,
    repository: Option<String>,
}

struct Registry {
    /// Base recipes by name, in file name order.
    base: Vec<(String, &'static str)>,
    /// Project recipes by upstream `owner/repo` (as written), in file name order.
    project: Vec<(String, &'static str)>,
}

fn registry() -> &'static Registry {
    static REGISTRY: OnceLock<Registry> = OnceLock::new();
    REGISTRY.get_or_init(|| {
        let mut r = Registry {
            base: Vec::new(),
            project: Vec::new(),
        };
        for (file, text) in FILES {
            let header: Header = toml::from_str(text).unwrap_or_else(|e| panic!("built-in recipe {file}: {e}"));
            if let Some(repo) = header.repository {
                r.project.push((repo, text));
            } else if let Some(name) = header.name {
                r.base.push((name, text));
            }
        }
        r
    })
}

/// The base recipe named `name`.
pub fn base(name: &str) -> Option<&'static str> {
    registry().base.iter().find(|(n, _)| n == name).map(|(_, t)| *t)
}

/// The names of the base recipes, in file name order.
pub fn base_names() -> Vec<&'static str> {
    registry().base.iter().map(|(n, _)| n.as_str()).collect()
}

/// The project recipe for the upstream `repo` (compared ignoring case), with
/// the repository as the recipe writes it.
pub fn project(repo: &str) -> Option<(&'static str, &'static str)> {
    registry()
        .project
        .iter()
        .find(|(r, _)| r.eq_ignore_ascii_case(repo))
        .map(|(r, t)| (r.as_str(), *t))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::recipes::validate::{LayerKind, parse_recipe};

    #[test]
    fn the_built_in_recipes_are_two_base_and_two_project_recipes() {
        assert_eq!(base_names(), ["bun-ts", "rust-cargo"]);
        assert_eq!(project("rtk-ai/rtk").map(|p| p.0), Some("rtk-ai/rtk"));
        assert_eq!(project("Tals/Corgi").map(|p| p.0), Some("tals/corgi"));
        assert_eq!(project("acme/widget"), None);
        assert_eq!(base("nope"), None);
    }

    #[test]
    fn every_built_in_recipe_passes_validation_for_its_layer() {
        for name in base_names() {
            let r = parse_recipe(base(name).unwrap(), &format!("{name} recipe"), LayerKind::Base).unwrap();
            assert_eq!(r.name.as_deref(), Some(name));
            assert!(r.detect_files.is_some_and(|d| !d.is_empty()), "{name}");
        }
        for repo in ["rtk-ai/rtk", "tals/corgi"] {
            let (_, text) = project(repo).unwrap();
            let r = parse_recipe(text, &format!("{repo} recipe"), LayerKind::Project).unwrap();
            assert_eq!(r.repository.as_deref(), Some(repo));
            assert!(r.base.is_some(), "{repo}");
        }
    }

    #[test]
    fn every_built_in_recipe_starts_with_the_schema_line() {
        for (file, text) in FILES {
            assert!(
                text.starts_with("#:schema https://ro14nd.de/debaser/schemas/recipe-2.json\n"),
                "{file}"
            );
        }
    }
}
