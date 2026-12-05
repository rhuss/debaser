//! `debaser rollback` (port of `src/cli/commands/rollback.ts`).

use crate::cli::args::Options;
use crate::cli::outcome::Outcome;
use crate::core::context::Context;
use crate::core::errors::Result;

pub fn run(ctx: &mut Context, _o: &Options) -> Result<Outcome> {
    ctx.list_of()?;
    crate::run::rollback::rollback(ctx)
}
