//! Reading `add` arguments and dispatching to the source kinds (port of
//! `src/plugins/sources/parse.ts`).

use super::{FetchContext, FetchSpec, FetchedPatch, ParseContext, Source, branch, fork_branch, pr, registry};
use crate::core::errors::{Error, Result};
use crate::core::text::js_trim;
use crate::git::remotes::repository_of;

pub use super::fork_branch::url_problem;
pub use super::github::{github_base, slug};

/// The source an `add` argument names (`#123`, `owner/repo#12`, `owner/repo:branch`,
/// a GitHub pull or tree URL, `<git url>#branch=<name>`, or a branch name).
pub fn parse(arg: &str, upstream_repo: &str) -> Result<Source> {
    let text = js_trim(arg);
    let ctx = ParseContext { upstream_repo };
    registry::KINDS
        .iter()
        .find_map(|(_, parse)| parse(text, &ctx))
        .ok_or_else(|| Error::msg(format!("cannot read {arg} as a patch source")))
}

/// A source's name everywhere it is shown, and its identity in the patch list.
pub fn display(s: &Source) -> String {
    match s {
        Source::Branch { name } => name.clone(),
        Source::Pr { repo, number } => pr::display(repo, *number),
        Source::ForkBranch { repo, url, branch } => fork_branch::display(repo.as_deref(), url.as_deref(), branch),
    }
}

/// A source as a file name.
pub fn source_slug(s: &Source) -> String {
    slug(&display(s))
}

/// The private ref a source is fetched to; `None` for an own branch.
pub fn private_ref(s: &Source) -> Option<String> {
    match s {
        Source::Branch { .. } => None,
        Source::Pr { repo, number } => Some(pr::private_ref(repo, *number)),
        Source::ForkBranch { repo, url, branch } => {
            Some(fork_branch::private_ref(repo.as_deref(), url.as_deref(), branch))
        }
    }
}

/// The source's web page, when it has one.
pub fn link(s: &Source) -> Option<String> {
    match s {
        Source::Branch { .. } => None,
        Source::Pr { repo, number } => Some(pr::link(repo, *number)),
        Source::ForkBranch { repo, branch, .. } => fork_branch::link(repo.as_deref(), branch),
    }
}

/// The repository the patch's commits come from; `None` for an own branch.
pub fn head_repository(s: &Source, ctx: &FetchContext) -> Option<String> {
    match s {
        Source::Branch { .. } => None,
        Source::Pr { repo, number } => pr::head_repository(repo, *number, ctx),
        Source::ForkBranch { repo, url, .. } => fork_branch::head_repository(repo.as_deref(), url.as_deref()),
    }
}

/// The one `git fetch` a source needs, `None` for an own branch without an
/// origin remote; [`fetched_source`] takes over once it ran (the fetch pool,
/// `run::fetch`, runs it).
pub fn fetch_spec(s: &Source, ctx: &FetchContext) -> Option<FetchSpec> {
    match s {
        Source::Branch { name } => branch::fetch_spec(name, ctx),
        Source::Pr { repo, number } => Some(pr::fetch_spec(repo, *number, ctx)),
        Source::ForkBranch { repo, url, branch } => {
            Some(fork_branch::fetch_spec(repo.as_deref(), url.as_deref(), branch, ctx))
        }
    }
}

/// The fetched source once its fetch ran (`failed`: the fetch's error text).
pub fn fetched_source(s: &Source, ctx: &FetchContext, failed: Option<String>) -> Result<FetchedPatch> {
    match s {
        Source::Branch { name } => branch::fetched(name, ctx, failed),
        Source::Pr { repo, number } => pr::fetched(repo, *number, ctx, failed),
        Source::ForkBranch { repo, url, branch } => {
            fork_branch::fetched(repo.as_deref(), url.as_deref(), branch, ctx, failed)
        }
    }
}

/// One source's identity however it is spelled: `owner/repo` by repository
/// case-insensitively, a fork branch by its repository and branch.
pub fn source_key(s: &Source) -> String {
    match s {
        Source::Branch { name } => format!("branch:{name}"),
        Source::Pr { repo, number } => format!("pr:{}#{number}", repo.to_lowercase()),
        Source::ForkBranch { repo, url, branch } => {
            let place = url
                .clone()
                .unwrap_or_else(|| format!("github.com/{}", repo.as_deref().unwrap_or("undefined")));
            let full = repository_of(&place);
            let parts: Vec<&str> = full.split('/').collect();
            format!("fork:{}:{branch}", parts[parts.len().saturating_sub(2)..].join("/"))
        }
    }
}

/// Whether two sources name the same patch.
pub fn same_source(a: &Source, b: &Source) -> bool {
    source_key(a) == source_key(b)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pr(repo: &str, number: u64) -> Source {
        Source::Pr {
            repo: repo.into(),
            number,
        }
    }
    fn fork(repo: Option<&str>, url: Option<&str>, branch: &str) -> Source {
        Source::ForkBranch {
            repo: repo.map(String::from),
            url: url.map(String::from),
            branch: branch.into(),
        }
    }

    #[test]
    fn add_arguments_name_upstream_prs_other_repositories_prs_and_branches_or_own_branches() {
        let up = "acme/widget";
        let p = |arg: &str| parse(arg, up).unwrap();
        assert_eq!(p("#123"), pr(up, 123));
        assert_eq!(p("123"), pr(up, 123));
        assert_eq!(p("https://github.com/acme/widget/pull/123"), pr(up, 123));
        assert_eq!(p("other/widget#2"), pr("other/widget", 2));
        assert_eq!(p("https://github.com/other/widget/pull/2/"), pr("other/widget", 2));
        assert_eq!(
            p("other/widget:voice/dictation"),
            fork(Some("other/widget"), None, "voice/dictation")
        );
        assert_eq!(
            p("https://github.com/other/widget/tree/voice"),
            fork(Some("other/widget"), None, "voice")
        );
        assert_eq!(
            p("https://git.example.org/x/widget.git#branch=fix"),
            fork(None, Some("https://git.example.org/x/widget.git"), "fix")
        );
        assert_eq!(
            p("fix-jump-to-blocked"),
            Source::Branch {
                name: "fix-jump-to-blocked".into()
            }
        );
        assert_eq!(
            p("feature/x"),
            Source::Branch {
                name: "feature/x".into()
            }
        );
    }

    #[test]
    fn sources_display_as_the_report_names_them_and_slug_into_file_names() {
        let up = "acme/widget";
        let shown = |arg: &str| display(&parse(arg, up).unwrap());
        assert_eq!(shown("#109"), "acme/widget#109");
        assert_eq!(shown("other/widget#2"), "other/widget#2");
        assert_eq!(shown("other/widget:voice"), "other/widget:voice");
        assert_eq!(shown("my-branch"), "my-branch");
        assert_eq!(
            shown("https://git.example.org/x/widget.git#branch=fix"),
            "https://git.example.org/x/widget.git:fix"
        );
        assert_eq!(slug("acme/widget#109"), "acme-widget-109");
        assert_eq!(slug("other/widget:Voice_Dictation"), "other-widget-voice-dictation");
        assert_eq!(
            private_ref(&pr("other/widget", 2)).as_deref(),
            Some("refs/debaser/other/widget/pull/2")
        );
        assert_eq!(
            private_ref(&fork(Some("other/widget"), None, "voice")).as_deref(),
            Some("refs/debaser/other/widget/heads/voice")
        );
        assert_eq!(private_ref(&Source::Branch { name: "x".into() }), None);
        assert_eq!(
            link(&pr("other/widget", 2)).as_deref(),
            Some("https://github.com/other/widget/pull/2")
        );
        assert_eq!(
            link(&fork(Some("other/widget"), None, "a/b#c")).as_deref(),
            Some("https://github.com/other/widget/tree/a/b%23c")
        );
    }

    #[test]
    fn a_tree_url_drops_one_trailing_slash_and_a_url_branch_splits_at_the_last_marker() {
        let up = "acme/widget";
        assert_eq!(
            parse("https://github.com/o/w/tree/a/b/", up).unwrap(),
            fork(Some("o/w"), None, "a/b")
        );
        assert_eq!(
            parse("u#branch=x#branch=y", up).unwrap(),
            fork(None, Some("u#branch=x"), "y")
        );
        assert!(parse("  ", up).is_err());
    }

    #[test]
    fn sources_are_the_same_however_they_are_spelled() {
        assert!(same_source(&pr("Acme/Widget", 3), &pr("acme/widget", 3)));
        assert!(same_source(
            &fork(Some("Other/Widget"), None, "b"),
            &fork(None, Some("git@github.com:other/widget.git"), "b")
        ));
        assert!(!same_source(
            &fork(Some("o/w"), None, "b"),
            &fork(Some("o/w"), None, "c")
        ));
    }
}
