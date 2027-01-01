use crate::core::errors::{Error, Result};
use crate::core::patchlist::{Patch, Source, Substitution};
use crate::core::runstate::Skip;
use crate::git::git::{fetch_refs, is_ancestor, valid_branch_name};
use crate::git::remotes::{push_url, without_credentials};
use crate::github::gh::pr_info_with;
use crate::plugins::sources::parse::display;
use crate::plugins::sources::{FetchContext, FetchedPatch, FetchedPr, branch};
use crate::run::merged_state::{merge_commit_in, merged_on_upstream};

pub(crate) fn source_error(patch: &Patch, reason: impl AsRef<str>) -> Error {
    let shown = display(&patch.source);
    Error::explained(
        format!("{shown}: {}", reason.as_ref()),
        vec![format!(
            "  prepare a fresh copy with debaser substitute {shown} <new-branch>, or run debaser substitute {shown} --clear"
        )],
    )
}

pub(crate) fn matches_fork(ctx: &FetchContext<'_>, copy: &Substitution) -> bool {
    push_url(ctx.snap, "origin").is_some_and(|url| without_credentials(&url) == copy.fork)
}

pub(crate) fn resolve(
    patch: &Patch,
    copy: &Substitution,
    ctx: &FetchContext<'_>,
    original: Result<FetchedPatch>,
) -> Result<(FetchedPatch, Option<Skip>)> {
    let Source::Pr { repo, number } = &patch.source else {
        return Err(source_error(patch, "substitution requires a pull request"));
    };
    let merged = |pr: &FetchedPr| {
        merged_on_upstream(pr.state, repo, &ctx.upstream.repo)
            && merge_commit_in(ctx.repo, pr.merge_commit.as_deref(), &ctx.upstream.tip)
    };
    let original = match original {
        Ok(fetched) => fetched,
        Err(_) => {
            // A merged PR may lose its advertised head. A reachable merge commit
            // still suffices to skip; a cached head does not establish freshness.
            let landed = pr_info_with(repo, *number, ctx.env, ctx.cancel)
                .map(|p| FetchedPr {
                    state: p.state,
                    title: p.title,
                    merge_commit: p.merge_commit,
                    url: p.url,
                    body: p.body,
                })
                .filter(&merged);
            if let Some(meta) = landed {
                let commit = meta.merge_commit.clone().unwrap_or_default();
                return Ok((
                    FetchedPatch {
                        r#ref: commit.clone(),
                        commit,
                        pr: Some(meta),
                        notes: Vec::new(),
                        older: None,
                        divergence: None,
                    },
                    Some(Skip::Merged),
                ));
            }
            return Err(source_error(patch, "cannot verify the original PR head"));
        }
    };
    if original.pr.as_ref().is_some_and(merged) || is_ancestor(ctx.repo, &original.commit, &ctx.upstream.tip) {
        return Ok((original, Some(Skip::Merged)));
    }
    if original.commit != copy.original_head {
        return Err(source_error(
            patch,
            format!(
                "original PR head moved from {} to {}",
                copy.original_head, original.commit
            ),
        ));
    }
    if !matches_fork(ctx, copy) {
        return Err(source_error(patch, "origin no longer pushes to the recorded fork"));
    }
    if !valid_branch_name(ctx.repo, &copy.branch) {
        return Err(source_error(patch, "invalid substitute branch"));
    }
    let failed =
        branch::fetch_spec(&copy.branch, ctx).and_then(|s| fetch_refs(ctx.repo, &s.from, &[&s.refspec], ctx.cancel));
    let mut effective = branch::fetched(&copy.branch, ctx, failed)
        .map_err(|e| source_error(patch, format!("cannot use substitute {}: {e}", copy.branch)))?;
    effective.pr = original.pr;
    effective.notes.extend(original.notes);
    Ok((effective, None))
}
