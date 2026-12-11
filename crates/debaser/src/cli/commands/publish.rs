//! `debaser publish` (spec 009, FR-008): publishes the integration branch as
//! it is, with the same rules as a publish at the end of a build, when its tip
//! is the last build debaser finished or the build `rollback` restored. It
//! writes no run report and leaves earlier reports as they are.

use crate::ask::{Answer, Question};
use crate::cli::args::Options;
use crate::cli::outcome::Outcome;
use crate::core::context::Context;
use crate::core::errors::{Error, Result};
use crate::git::git::rev_parse;
use crate::publish::record::{built, load};
use crate::publish::target::no_target;
use crate::publish::{Adopt, Consent, Hooks, publish};
use crate::run::preflight::publish_preflight;
use crate::run::r#where::refuse_while_running;

pub fn run(ctx: &mut Context, o: &Options) -> Result<Outcome> {
    let list = ctx.list_of()?.clone();
    let Some(target) = list.publish.clone() else {
        return Err(no_target(&ctx.dir, "publish"));
    };
    // A stopped or running run is finished (continue) or undone (rollback) first, as for the other commands.
    refuse_while_running(ctx)?;
    // Only what debaser finished: not a commit made by hand on the integration branch.
    let tip = rev_parse(&ctx.home, &format!("refs/heads/{}", list.branch));
    let record = tip
        .filter(|tip| built(&ctx.home).as_ref() == Some(tip))
        .and_then(|tip| load(&ctx.dir, &tip))
        .ok_or_else(|| {
            Error::explained(
                "only a build debaser finished can be published; build again",
                Vec::new(),
            )
        })?;
    publish_preflight(ctx)?;
    let consent = Consent {
        requested: true,
        adopt: if o.adopt { Adopt::Any } else { Adopt::No },
        terminal: ctx.asker.terminal(),
    };
    let ctx: &Context = ctx;
    let publication = publish(ctx, &record, &target, &consent, &mut Asking(ctx))?;
    Ok(Outcome {
        json: serde_json::to_value(&publication).ok(),
        ..Outcome::new(publication.exit(), vec![publication.line()])
    })
}

/// `debaser publish` asks on the terminal, and times nothing: it writes no report.
struct Asking<'a>(&'a Context);

impl Hooks for Asking<'_> {
    fn ask(&mut self, q: &Question) -> Result<Answer> {
        self.0.asker.ask(q)
    }
}
