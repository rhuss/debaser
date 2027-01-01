use crate::cli::args::Options;
use crate::cli::outcome::Outcome;
use crate::core::context::Context;
use crate::core::errors::{Error, Exit, Result};
use crate::core::order::resolve_ref;
use crate::core::patchlist::{self, PatchList, Source, Substitution};
use crate::git::git::{self, valid_branch_name};
use crate::git::refs::{self, Old, RefUpdate, ZERO};
use crate::git::remotes::{same_repository, without_credentials};
use crate::github::gh::pr_info;
use crate::plugins::sources::parse::display;
use crate::publish::target::published_own_branch;
use crate::rebase::select::{fork_problem, origin_push_url};
use crate::run::fetch::fetch_patch;
use crate::run::r#where::refuse_while_running;

pub fn run(ctx: &mut Context, o: &Options) -> Result<Outcome> {
    let (arg, name) = match o.positionals.as_slice() {
        [arg] if o.clear != o.handoff => (arg, None),
        [arg, name] if !o.clear && !o.handoff => (arg, Some(name.as_str())),
        _ => return Err(Error::Usage("substitute <pr> <branch> | --clear | --handoff".into())),
    };
    refuse_while_running(ctx)?;
    let mut list = ctx.list_of()?.clone();
    let index = resolve_ref(&list.patches, arg, &list.upstream.repo)?;
    if o.handoff {
        return Ok(Outcome::new(
            Exit::Ok,
            crate::report::substitution::render(ctx, &list.patches[index])?,
        ));
    }
    let shown = display(&list.patches[index].source);
    let Some(name) = name else {
        if list.patches[index].substitution.is_none() {
            return Err(Error::msg(format!("{shown} has no substitute")));
        }
        patchlist::save_substitution(&ctx.dir, &list.patches, index, None)?;
        list.patches[index].substitution = None;
        ctx.list = Some(list);
        return Ok(Outcome::new(Exit::Ok, vec![format!("using {shown} directly")]));
    };
    let copy = prepare(ctx, &list, index, name)?;
    let reference = refs::branch(name);
    refs::try_update_refs(
        &ctx.repo,
        &[RefUpdate {
            name: reference.clone(),
            value: copy.original_head.clone(),
            old: Old::Absent,
        }],
        "debaser substitute",
    )
    .map_err(Error::msg)?;
    let head = copy.original_head.clone();
    if let Err(error) = patchlist::save_substitution(&ctx.dir, &list.patches, index, Some(&copy)) {
        let removed = refs::update_refs(
            &ctx.repo,
            &[RefUpdate {
                name: reference,
                value: ZERO.into(),
                old: Old::Is(head),
            }],
        );
        return Err(if removed {
            error
        } else {
            Error::msg(format!("{error}; could not roll back creation of {name}"))
        });
    }
    list.patches[index].substitution = Some(copy);
    ctx.list = Some(list);
    Ok(Outcome::new(Exit::Ok, vec![format!("using {name} for {shown}")]))
}

fn prepare(ctx: &Context, list: &PatchList, index: usize, branch: &str) -> Result<Substitution> {
    let patch = &list.patches[index];
    let shown = display(&patch.source);
    let Source::Pr { repo, number } = &patch.source else {
        return Err(Error::msg(format!("{shown} is not a pull request")));
    };
    if patch.pin.is_some() {
        return Err(Error::msg(format!("{shown} is pinned")));
    }
    let upstream = ctx.upstream_remote()?;
    if let Some(problem) = fork_problem(ctx.snapshot()?, list, &upstream) {
        return Err(Error::msg(problem));
    }
    let url = origin_push_url(&ctx.repo)?;
    let head = pr_info(repo, *number, &ctx.env)
        .and_then(|pr| pr.head)
        .ok_or_else(|| Error::msg(format!("cannot identify the head repository of {shown}")))?;
    if same_repository(&head.repo, &crate::git::remotes::repository_of(&url)) {
        return Err(Error::msg(format!("{shown} already comes from your fork")));
    }
    if !patchlist::is_branch_name(branch) || !valid_branch_name(&ctx.repo, branch) {
        return Err(Error::msg(format!("invalid substitute branch {branch}")));
    }
    let reserved = [
        list.branch.as_str(),
        &format!("{}-prev", list.branch),
        &list.upstream.branch,
    ];
    if reserved.contains(&branch) || published_own_branch(&ctx.repo, list) == Some(branch) {
        return Err(Error::msg(format!("{branch} is a reserved branch")));
    }
    if list.patches.iter().any(|p| {
        matches!(&p.source, Source::Branch { name } if name == branch)
            || p.substitution.as_ref().is_some_and(|s| s.branch == branch)
    }) || ctx.snapshot()?.branch_exists(branch)
        || remote_branch(ctx, &url, branch)?.is_some()
    {
        return Err(Error::msg(format!(
            "branch {branch} already exists or belongs to a patch"
        )));
    }
    let original_upstream = git::fetch_remote(&ctx.repo, &upstream, &list.upstream.branch)?;
    let mut original = patch.clone();
    original.substitution = None;
    let original_head = fetch_patch(ctx, &original, &original_upstream, &mut Vec::new())?
        .commit
        .ok_or_else(|| Error::msg(format!("cannot resolve the original head of {shown}")))?;
    Ok(Substitution {
        branch: branch.into(),
        fork: without_credentials(&url),
        original_head,
        original_upstream,
    })
}

fn remote_branch(ctx: &Context, url: &str, branch: &str) -> Result<Option<String>> {
    let tip = crate::git::remotes::remote_tip(&ctx.repo, url, &refs::branch(branch))
        .map_err(|_| Error::msg(format!("cannot verify branch {branch} on the fork")))?;
    Ok((!tip.is_empty()).then_some(tip))
}
