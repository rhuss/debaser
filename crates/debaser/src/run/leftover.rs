//! Temporary files a build leaves behind (port of `src/run/leftover.ts`).
//!
//! 0.1.2 kept the recipe's globs in a module variable that loading the recipe
//! set (`setLeftovers`); here the caller builds [`Leftovers`] from the
//! effective recipe's `temporary_files`.

use crate::core::context::Context;
use crate::steps::glob::Glob;

/// The temporary files of a build: the built-in `.<hash>.bun-build` pattern an
/// interrupted `bun build` writes, plus the recipe's `temporary_files` globs.
#[derive(Debug, Default)]
pub struct Leftovers {
    globs: Vec<Glob>,
}

impl Leftovers {
    pub fn new(globs: &[String]) -> Leftovers {
        Leftovers {
            globs: globs.iter().map(|g| Glob::new(g)).collect(),
        }
    }

    /// The leftovers of the context's recipe (only the built-in pattern before
    /// a recipe is resolved).
    pub fn of(ctx: &Context) -> Leftovers {
        Leftovers::new(ctx.recipe.as_ref().map_or(&[][..], |r| &r.temporary_files))
    }

    /// Whether the repo-relative `path` is a temporary file, never part of a fix.
    pub fn matches(&self, path: &str) -> bool {
        bun_build(path) || self.globs.iter().any(|g| g.matches(path))
    }
}

/// `/(^|\/)\.[^/]+\.bun-build$/`.
fn bun_build(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    name.len() > ".".len() + ".bun-build".len() && name.starts_with('.') && name.ends_with(".bun-build")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_interrupted_bun_build_and_the_recipes_globs_are_leftovers() {
        let none = Leftovers::new(&[]);
        assert!(none.matches(".a1b2.bun-build"));
        assert!(none.matches("src/.a1b2.bun-build"));
        assert!(!none.matches("a1b2.bun-build"));
        assert!(!none.matches("..bun-build"));
        assert!(!none.matches(".x.bun-build/inside"));
        assert!(!none.matches("coverage/lcov.info"));
        let recipe = Leftovers::new(&["coverage/**".to_string(), "*.tmp".to_string()]);
        assert!(recipe.matches("coverage/lcov.info"));
        assert!(recipe.matches("notes.tmp"));
        assert!(!recipe.matches("src/main.rs"));
    }
}
