//! A pull request on upstream or any other GitHub repository (port of
//! `src/plugins/sources/pr.ts`).

use std::sync::LazyLock;

use regex_lite::Regex;

use super::github::{REPO_NAME, github_base};
use super::{FetchContext, FetchSpec, FetchedPatch, FetchedPr, ParseContext, Source};
use crate::core::errors::{Error, Result};
use crate::git::{git, refs};
use crate::github::gh::pr_info_with;

/// The source kind's name.
pub const KIND: &str = "pr";

static BARE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^#?([0-9]+)$").unwrap());
static URL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&format!(r"^https://github\.com/({REPO_NAME})/pull/([0-9]+)/?$")).unwrap());
static NAMED: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!(r"^({REPO_NAME})#([0-9]+)$")).unwrap());

/// `#123`, `123`, `owner/repo#12` or a GitHub pull request URL.
pub fn parse(text: &str, ctx: &ParseContext) -> Option<Source> {
    let pr = |repo: &str, n: &str| {
        n.parse().ok().map(|number| Source::Pr {
            repo: repo.to_string(),
            number,
        })
    };
    if let Some(m) = BARE.captures(text) {
        return pr(ctx.upstream_repo, &m[1]);
    }
    if let Some(m) = URL.captures(text).or_else(|| NAMED.captures(text)) {
        return pr(&m[1], &m[2]);
    }
    None
}

pub fn display(repo: &str, number: u64) -> String {
    format!("{repo}#{number}")
}

pub fn private_ref(repo: &str, number: u64) -> String {
    refs::pull(repo, number)
}

pub fn link(repo: &str, number: u64) -> String {
    format!("https://github.com/{repo}/pull/{number}")
}

/// The repository the pull request is opened from, as gh tells it.
pub fn head_repository(repo: &str, number: u64, ctx: &FetchContext) -> Option<String> {
    pr_info_with(repo, number, ctx.env, ctx.cancel)
        .and_then(|info| info.head)
        .map(|h| h.repo)
}

/// The fetch of the pull request's head into its private ref: from the
/// upstream remote for an upstream PR, else from the PR's repository.
pub fn fetch_spec(repo: &str, number: u64, ctx: &FetchContext) -> FetchSpec {
    let from = if repo.to_lowercase() == ctx.upstream.repo.to_lowercase() {
        ctx.upstream.remote.clone()
    } else {
        format!("{}/{repo}.git", github_base(ctx.env))
    };
    FetchSpec {
        from,
        refspec: format!("+refs/pull/{number}/head:{}", refs::pull(repo, number)),
    }
}

/// The pull request once its fetch ran (`failed`: its error text): its
/// commit and what gh tells about it.
pub fn fetched(repo: &str, number: u64, ctx: &FetchContext, failed: Option<String>) -> Result<FetchedPatch> {
    let r#ref = refs::pull(repo, number);
    if let Some(failed) = failed {
        return Err(Error::msg(format!("cannot fetch {repo}#{number}: {failed}")));
    }
    let info = pr_info_with(repo, number, ctx.env, ctx.cancel);
    let commit = git::rev_parse(ctx.repo, &r#ref).unwrap_or_default();
    // Without gh the PR's state is unknown: a PR merged by squash or rebase is merged again.
    let notes = if info.is_some() {
        Vec::new()
    } else {
        vec![
            "warning: gh could not tell the PR's state (is gh installed and signed in?); it is merged unless upstream already has its commits"
                .to_string(),
        ]
    };
    Ok(FetchedPatch {
        commit,
        r#ref,
        pr: info.map(|i| FetchedPr {
            state: i.state,
            title: i.title,
            merge_commit: i.merge_commit,
            url: i.url,
            body: i.body,
        }),
        notes,
        older: None,
        divergence: None,
    })
}
