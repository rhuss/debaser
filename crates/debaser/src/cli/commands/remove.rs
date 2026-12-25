//! `debaser remove` (port of `src/cli/commands/remove.ts`): moves a patch to
//! the retired list with today's date and a reason (FR-003).

use crate::ask::{Answer, Question};
use crate::cli::args::Options;
use crate::cli::commands::add::{named, today};
use crate::cli::outcome::Outcome;
use crate::core::context::Context;
use crate::core::errors::{Error, Exit, Result};
use crate::core::order::resolve_ref;
use crate::core::patchlist::{self, PatchList, RetiredPatch};
use crate::plugins::sources::parse::{display, same_source};

/// The 0-based live index `remove` names: `--index <n>`, or a source argument.
fn target(ctx: &Context, list: &PatchList, o: &Options) -> Result<usize> {
    let arg = o.positionals.first();
    if let Some(index) = &o.index {
        if arg.is_some() {
            return Err(Error::Usage("remove takes a source or --index <n>, not both".into()));
        }
        if index.is_empty() || !index.bytes().all(|b| b.is_ascii_digit()) {
            return Err(Error::Usage("--index takes a position number as in list (3)".into()));
        }
        return resolve_ref(&list.patches, index, &list.upstream.repo);
    }
    let (source, shown) = named(ctx, arg.map(String::as_str), &list.upstream.repo)?;
    // The same source however it is spelled (URL form, repository case), as `add` compares.
    if let Some(found) = list.patches.iter().position(|p| same_source(&p.source, &source)) {
        return Ok(found);
    }
    let arg = arg.map(String::as_str).unwrap_or_default();
    let number = (!arg.is_empty() && arg.bytes().all(|b| b.is_ascii_digit()))
        .then(|| arg.parse::<usize>().ok())
        .flatten()
        .filter(|n| (1..=list.patches.len()).contains(n));
    Err(Error::msg(match number {
        Some(n) => format!(
            "{shown} is not in the list; did you mean --index {n} ({})?",
            display(&list.patches[n - 1].source)
        ),
        None => format!("{shown} is not in the list"),
    }))
}

pub fn run(ctx: &mut Context, o: &Options) -> Result<Outcome> {
    let mut list = ctx.list_of()?.clone();
    let index = target(ctx, &list, o)?;
    let shown = display(&list.patches[index].source);
    let mut reason = o.reason.clone().filter(|r| !r.is_empty());
    if reason.is_none()
        && let Answer::Text(text) = ctx.asker.ask(&Question::RetireReason { display: shown.clone() })?
    {
        reason = Some(text).filter(|t| !t.is_empty());
    }
    let Some(reason) = reason else {
        return Err(Error::msg(format!("removing {shown} needs --reason")));
    };
    let retired = RetiredPatch {
        patch: list.patches[index].clone(),
        retired: today(),
        reason: reason.clone(),
    };
    patchlist::save_retired(&ctx.dir, &list.patches, index, &retired)?;
    list.patches.remove(index);
    list.retired.push(retired);
    ctx.list = Some(list);
    Ok(Outcome::new(Exit::Ok, vec![format!("retired {shown}: {reason}")]))
}
