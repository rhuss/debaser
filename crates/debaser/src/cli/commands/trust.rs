//! `debaser trust` (port of `src/cli/commands/trust.ts`; FR-042): shows the
//! project repository's recipe commands at the fetched upstream tip and records
//! its fingerprint after confirmation.

use crate::ask::{Answer, Question};
use crate::cli::outcome::Outcome;
use crate::core::context::Context;
use crate::core::errors::{Error, Exit, Result};
use crate::recipes::trust::{REPO_RECIPE_PATH, commands_of, load_trust, read_repo_recipe, record_trust};
use crate::run::base::{fetch_base, known_base};

fn ok(line: String) -> Result<Outcome> {
    Ok(Outcome::new(Exit::Ok, vec![line]))
}

pub fn run(ctx: &mut Context) -> Result<Outcome> {
    let list = ctx.list_of()?.clone();
    // The recipe at the base a build uses: the pin when pinned (spec 014), so
    // a pinned build and `trust` hash the same recipe. A fetch that fails
    // falls back to what the repository already has.
    let tip = match fetch_base(ctx, &list, "trust") {
        Ok(base) => {
            // A moved tag or an unreachable upstream, as a build warns about it.
            for w in &base.warnings {
                ctx.progress(&format!("warning: {w}"));
            }
            Some(base.tip)
        }
        Err(e) => match known_base(ctx, &list)?.tip {
            Some(tip) => Some(tip),
            None => return Err(e),
        },
    };
    let found = match &tip {
        Some(tip) => read_repo_recipe(&ctx.repo, tip)?,
        None => None,
    };
    let (Some(found), Some(tip)) = (found, tip.clone()) else {
        let at = tip.as_deref().map_or("its tip", |t| &t[..t.len().min(7)]);
        return ok(format!(
            "debaser: {} has no {REPO_RECIPE_PATH} at {at}; nothing to trust",
            list.upstream.repo
        ));
    };
    let sha7 = &tip[..tip.len().min(7)];
    let known = load_trust(&ctx.dir).trusted.remove(&list.upstream.repo);
    if known.as_ref().is_some_and(|k| k.sha256 == found.sha256) {
        return ok(format!("debaser: {REPO_RECIPE_PATH} at {sha7} is already trusted"));
    }
    if !ctx.asker.terminal() {
        return Err(Error::explained(
            "trusting a recipe needs a terminal to confirm on",
            vec!["  or pass --trust-recipe to build".into()],
        ));
    }
    let mut text = vec![format!("{REPO_RECIPE_PATH} at {sha7} runs:")];
    text.extend(commands_of(&found.recipe, ".debaser/").iter().map(|c| format!("  {c}")));
    text.push("Trust it? [y/N] ".into());
    let question = Question::TrustRecipe {
        repo: list.upstream.repo.clone(),
        path: REPO_RECIPE_PATH.into(),
        sha7: sha7.into(),
        text: text.join("\n"),
        changed: known.is_some(),
    };
    if ctx.asker.ask(&question)? != Answer::Yes {
        return Err(Error::msg(format!("{REPO_RECIPE_PATH} was not trusted")));
    }
    record_trust(ctx, &found.sha256)?;
    ok(format!(
        "debaser: trusted {REPO_RECIPE_PATH} at {sha7} (sha256 {})",
        &found.sha256[..found.sha256.len().min(12)]
    ))
}
