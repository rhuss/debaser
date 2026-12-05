//! `debaser build` (port of `src/cli/commands/build.ts`).

use crate::cli::args::Options;
use crate::cli::outcome::Outcome;
use crate::core::context::Context;
use crate::core::errors::Result;
use crate::run::build::{BuildOptions, build};

pub fn run(ctx: &mut Context, o: &Options) -> Result<Outcome> {
    ctx.list_of()?;
    ctx.trust_recipe = o.trust_recipe;
    build(
        ctx,
        &BuildOptions {
            push: o.push,
            rebase: o.rebase,
            in_worktree: o.in_worktree,
        },
    )
}
