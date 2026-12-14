//! `debaser rebase` (port of `src/cli/commands/rebase.ts`).

use crate::cli::args::Options;
use crate::cli::outcome::Outcome;
use crate::core::context::Context;
use crate::core::errors::{Error, Result};
use crate::core::patchlist::RebaseMode;
use crate::run::rebase_phase::rebase_command;
use crate::run::resume::resume;

pub fn run(ctx: &mut Context, o: &Options) -> Result<Outcome> {
    ctx.list_of()?;
    ctx.trust_recipe = o.trust_recipe;
    // `rebase --skip-branch` is kept as a spelling of `continue --skip-branch`.
    if o.skip_branch {
        return resume(ctx, true);
    }
    if o.rebase == Some(RebaseMode::Off) {
        return Err(Error::Usage(
            "--rebase off rebases nothing; use all or conflicting".into(),
        ));
    }
    rebase_command(ctx, o.rebase, o.push, o.in_worktree, o.accept_fixes)
}
