//! `debaser build` (port of `src/cli/commands/build.ts`).

use crate::cli::args::Options;
use crate::cli::outcome::Outcome;
use crate::core::context::Context;
use crate::core::errors::Result;
use crate::publish::target::no_target;
use crate::run::build::{BuildOptions, build};

pub fn run(ctx: &mut Context, o: &Options) -> Result<Outcome> {
    let list = ctx.list_of()?;
    if (o.publish || o.adopt) && list.publish.is_none() {
        // `--adopt` implies `--publish`: both are refused as `--publish`.
        return Err(no_target(&ctx.dir, "--publish"));
    }
    ctx.trust_recipe = o.trust_recipe;
    build(
        ctx,
        &BuildOptions {
            push: o.push,
            rebase: o.rebase,
            in_worktree: o.in_worktree,
            // --adopt implies --publish.
            publish: o.publish || o.adopt,
            adopt: o.adopt,
            accept_fixes: o.accept_fixes,
        },
    )
}
