//! `debaser continue` (port of `src/cli/commands/continue.ts`). The module is
//! `continue_cmd` because `continue` is a Rust keyword.

use crate::cli::args::Options;
use crate::cli::outcome::Outcome;
use crate::core::context::Context;
use crate::core::errors::Result;
use crate::run::resume::resume;

pub fn run(ctx: &mut Context, o: &Options) -> Result<Outcome> {
    ctx.list_of()?;
    ctx.trust_recipe = o.trust_recipe;
    resume(ctx, o.skip_branch)
}
