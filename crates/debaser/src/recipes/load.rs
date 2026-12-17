//! Loading the effective recipe for a command (port of `src/recipes/load.ts`).

use crate::core::context::Context;
use crate::core::errors::Result;
use crate::git::git::{git, rev_parse};
use crate::recipes::resolve::{EffectiveRecipe, ResolveInput, resolve_recipe};
use crate::recipes::trust::repo_layer;

/// Resolves the effective recipe for this checkout and sets it on the context.
/// With the upstream tip, base detection and the repository recipe read that
/// commit (FR-042); without it, the last fetched upstream, else the checkout.
/// With `peek`, an untrusted repository recipe is left out instead of asked about.
pub fn load_recipe<'c>(ctx: &'c mut Context, tip: Option<&str>, peek: bool) -> Result<&'c EffectiveRecipe> {
    let at = match tip {
        Some(t) => Some(t.to_string()),
        None => {
            let branch = &ctx.list_of()?.upstream.branch;
            rev_parse(&ctx.repo, &format!("refs/remotes/{}/{branch}", ctx.upstream_remote()?))
        }
    };
    let repo_layer = match &at {
        Some(at) => repo_layer(ctx, at, peek)?,
        None => None,
    };
    let exists = |path: &str| {
        let spec = format!("{}:{path}", at.as_deref().unwrap_or_default());
        git(&ctx.repo, &["cat-file", "-e", &spec]).success()
    };
    let recipe = resolve_recipe(&ResolveInput {
        patch_list: ctx.list_of()?,
        dir: &ctx.dir,
        checkout: &ctx.repo,
        repo_layer,
        exists: at.is_some().then_some(&exists as &dyn Fn(&str) -> bool),
    })?;
    Ok(ctx.recipe.insert(recipe))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ask::NoTerminalAsker;
    use crate::cli::output::Output;
    use crate::core::patchlist::{Upstream, create};
    use crate::core::paths::Env;
    use crate::git::git::tests::Repo;

    fn context(repo: &Repo) -> Context {
        let mut ctx = Context::new(
            repo.dir.clone(),
            repo.dir.join(".git/debaser"),
            Env::new(),
            Output::capture().0,
            Box::new(NoTerminalAsker {
                offers_trust_recipe: false,
            }),
        );
        ctx.list = Some(create(Upstream {
            repo: "acme/widget".into(),
            remote: "upstream".into(),
            branch: "main".into(),
            pin: None,
        }));
        ctx
    }

    #[test]
    fn the_base_recipe_is_detected_at_the_last_fetched_upstream_else_in_the_checkout() {
        let repo = Repo::new("load");
        repo.write("Cargo.toml", "");
        repo.run(&["add", "-A"]);
        repo.run(&["commit", "-q", "-m", "cargo"]);
        repo.run(&["update-ref", "refs/remotes/upstream/main", "HEAD"]);
        repo.run(&["rm", "-q", "Cargo.toml"]);
        repo.write("bun.lock", "");
        repo.run(&["add", "-A"]);
        repo.run(&["commit", "-q", "-m", "bun"]);
        let mut ctx = context(&repo);
        assert_eq!(
            load_recipe(&mut ctx, None, false).unwrap().base.as_deref(),
            Some("rust-cargo")
        );
        assert_eq!(ctx.recipe.as_ref().unwrap().base.as_deref(), Some("rust-cargo"));
        let head = repo.run(&["rev-parse", "HEAD"]);
        assert_eq!(
            load_recipe(&mut ctx, Some(&head), false).unwrap().base.as_deref(),
            Some("bun-ts")
        );
        repo.run(&["update-ref", "-d", "refs/remotes/upstream/main"]);
        assert_eq!(
            load_recipe(&mut ctx, None, false).unwrap().base.as_deref(),
            Some("bun-ts")
        );
    }
}
