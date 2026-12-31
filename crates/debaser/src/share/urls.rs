//! The URLs a shared file holds (spec 014, research R8; FR-013, FR-016a,
//! FR-018): upstream as GitHub HTTPS, own branches as a public fork, and the
//! match of a clone's remotes against the file's upstream repository.

use std::path::Path;

use crate::core::patchlist::is_repo_name;
use crate::git::git::{git, lines};
use crate::git::remotes::without_credentials;
use crate::share::format::SharedSource;

/// The upstream repository's URL in a shared file, always from `upstream.repo`.
pub fn upstream_url(repo: &str) -> String {
    format!("https://github.com/{repo}.git")
}

/// `owner/repo` of a GitHub URL: HTTPS, `git@github.com:`, `ssh://` (any
/// user and port), or a URL under `github_base` (`DEBASER_GITHUB`, which test
/// worlds point at local bare repositories). `None` for any other URL.
pub fn github_repo_of(url: &str, github_base: &str) -> Option<String> {
    let url = url.trim();
    let base = github_base.trim_end_matches('/');
    // A `file://` base also matches its plain path, as git remotes name it.
    let plain = base.strip_prefix("file://").filter(|p| !p.is_empty());
    let under = |b: &str| url.strip_prefix(&format!("{b}/")).filter(|_| !b.is_empty());
    let rest = if let Some(rest) = under(base).or_else(|| plain.and_then(under)) {
        rest.to_string()
    } else if let Some(rest) = url.strip_prefix("git@github.com:") {
        rest.to_string()
    } else if let Some((scheme, after)) = url.split_once("://") {
        if !matches!(scheme.to_ascii_lowercase().as_str(), "https" | "http" | "ssh" | "git") {
            return None;
        }
        let (host, path) = after.split_once('/')?;
        let host = host.rsplit('@').next().unwrap_or(host);
        let host = host.split(':').next().unwrap_or(host);
        if !host.eq_ignore_ascii_case("github.com") && !host.eq_ignore_ascii_case("www.github.com") {
            return None;
        }
        path.to_string()
    } else {
        return None;
    };
    let rest = rest.trim_end_matches('/');
    let rest = rest.strip_suffix(".git").unwrap_or(rest);
    is_repo_name(rest).then(|| rest.to_string())
}

/// Where the receiver fetches own branches from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ForkRef {
    /// A GitHub repository, `owner/repo`.
    Repo(String),
    /// An HTTPS URL on another host, without credentials.
    Url(String),
}

impl ForkRef {
    /// The shared source of a branch of this fork (FR-012): exactly one of
    /// `repo` and `url`, as the shared file's fork-branch source spells it.
    pub fn branch_source(&self, branch: &str) -> SharedSource {
        match self {
            ForkRef::Repo(repo) => SharedSource::ForkBranch {
                repo: Some(repo.clone()),
                url: None,
                branch: branch.to_string(),
            },
            ForkRef::Url(url) => SharedSource::ForkBranch {
                repo: None,
                url: Some(url.clone()),
                branch: branch.to_string(),
            },
        }
    }
}

/// The fork as a shared file may name it (FR-013): GitHub (any spelling) as
/// `owner/repo`, HTTPS elsewhere without credentials; `None` for SSH on
/// another host, `file://` outside `github_base` and local paths, which a
/// receiver cannot fetch.
pub fn public_fork(url: &str, github_base: &str) -> Option<ForkRef> {
    if let Some(repo) = github_repo_of(url, github_base) {
        return Some(ForkRef::Repo(repo));
    }
    let lower = url.trim().to_ascii_lowercase();
    lower
        .starts_with("https://")
        .then(|| ForkRef::Url(without_credentials(url.trim())))
}

/// The URL a receiver fetches `fork` from: `{github_base}/owner/repo.git` for
/// a GitHub fork (`https://github.com/...` outside test worlds), the URL as
/// the shared file names it otherwise.
pub fn fork_url(fork: &ForkRef, github_base: &str) -> String {
    match fork {
        ForkRef::Repo(repo) => format!("{}/{repo}.git", github_base.trim_end_matches('/')),
        ForkRef::Url(url) => url.clone(),
    }
}

/// A URL as an export refusal names it (FR-014): without authority
/// credentials, as [`without_credentials`] drops them, and without the query
/// or fragment when it holds a credential of its own, so the token that
/// stops an export never shows in the message that stops it.
pub fn shown_url(url: &str) -> String {
    let url = match url.find(['?', '#']) {
        Some(at) if crate::share::credentials::credential_query(url) => {
            format!("{}{}...", &url[..at], &url[at..at + 1])
        }
        _ => url.to_string(),
    };
    without_credentials(&url)
}

/// The remote of the clone at `repo` that points at the GitHub repository
/// `owner_repo` (FR-018): compared as `owner/repo`, case-insensitively, after
/// git applied `insteadOf` rewrites (`ls-remote --get-url`). Without one,
/// every remote compared with what it points at (`owner/repo`, or the URL
/// without credentials off GitHub), for the refusal.
pub fn remote_for(repo: &Path, owner_repo: &str, github_base: &str) -> Result<String, Vec<(String, String)>> {
    let mut others = Vec::new();
    for remote in lines(&git(repo, &["remote"]).stdout_text()) {
        let url = git(repo, &["ls-remote", "--get-url", &remote]).stdout_text();
        let url = url.trim();
        match github_repo_of(url, github_base) {
            Some(found) if found.eq_ignore_ascii_case(owner_repo) => return Ok(remote),
            Some(found) => others.push((remote, found)),
            None => others.push((remote, without_credentials(url))),
        }
    }
    Err(others)
}

#[cfg(test)]
mod tests {
    use super::*;

    const GH: &str = "https://github.com";

    #[test]
    fn the_upstream_url_is_always_github_https() {
        assert_eq!(upstream_url("acme/widget"), "https://github.com/acme/widget.git");
    }

    #[test]
    fn github_urls_map_to_owner_repo_however_they_are_spelled() {
        for url in [
            "https://github.com/acme/widget.git",
            "https://github.com/acme/widget",
            "https://github.com/acme/widget/",
            "https://token@github.com/acme/widget.git",
            "git@github.com:acme/widget.git",
            "ssh://git@github.com/acme/widget.git",
            "ssh://git@github.com:22/acme/widget",
        ] {
            assert_eq!(github_repo_of(url, GH).as_deref(), Some("acme/widget"), "{url}");
        }
        let world = "file:///tmp/w/github";
        assert_eq!(
            github_repo_of("file:///tmp/w/github/me/widget.git", world).as_deref(),
            Some("me/widget")
        );
        assert_eq!(
            github_repo_of("/tmp/w/github/me/widget.git", world).as_deref(),
            Some("me/widget")
        );
        for url in [
            "https://gitlab.com/acme/widget.git",
            "git@gitlab.com:acme/widget.git",
            "/srv/git/widget.git",
            "file:///srv/git/widget.git",
            "https://github.com/acme",
        ] {
            assert_eq!(github_repo_of(url, GH), None, "{url}");
        }
    }

    #[test]
    fn a_public_fork_is_github_or_https_without_credentials() {
        assert_eq!(
            public_fork("git@github.com:me/widget.git", GH),
            Some(ForkRef::Repo("me/widget".into()))
        );
        assert_eq!(
            public_fork("https://user:secret@git.example.org/me/widget.git", GH),
            Some(ForkRef::Url("https://git.example.org/me/widget.git".into()))
        );
        for url in [
            "git@git.example.org:me/widget.git",
            "ssh://git.example.org/me/widget.git",
            "file:///srv/git/widget.git",
            "/srv/git/widget.git",
            "../widget",
        ] {
            assert_eq!(public_fork(url, GH), None, "{url}");
        }
    }

    #[test]
    fn a_receiver_fetches_a_fork_from_its_public_url() {
        assert_eq!(
            fork_url(&ForkRef::Repo("me/widget".into()), GH),
            "https://github.com/me/widget.git"
        );
        assert_eq!(
            fork_url(&ForkRef::Repo("me/widget".into()), "file:///tmp/w/github/"),
            "file:///tmp/w/github/me/widget.git"
        );
        let fork = public_fork("https://me:secret@git.example.org/me/widget.git", GH).unwrap();
        assert_eq!(fork_url(&fork, GH), "https://git.example.org/me/widget.git");
    }

    /// A refusal shows the URL without its credentials, the query included
    /// when it holds one (FR-014).
    #[test]
    fn a_url_shows_without_its_credentials_query_or_not() {
        assert_eq!(
            shown_url("https://me:secret@git.example.org/me/widget.git"),
            "https://git.example.org/me/widget.git"
        );
        assert_eq!(
            shown_url("https://git.example.org/me/widget.git?branch=topic"),
            "https://git.example.org/me/widget.git?branch=topic"
        );
        assert_eq!(
            shown_url("https://git.example.org/me/widget.git?access_token=glpat-x"),
            "https://git.example.org/me/widget.git?..."
        );
        assert_eq!(
            shown_url("https://git.example.org/me/widget.git#access_token=glpat-x"),
            "https://git.example.org/me/widget.git#..."
        );
        assert_eq!(
            shown_url("https://me:secret@git.example.org/me/widget.git?access_token=glpat-x"),
            "https://git.example.org/me/widget.git?..."
        );
    }

    #[test]
    fn a_clone_remote_matches_by_repository_and_insteadof_rewrites_count() {
        let r = crate::git::git::tests::Repo::new("urls");
        r.run(&["remote", "add", "origin", "git@github.com:me/widget.git"]);
        r.run(&["remote", "add", "upstream", "gh:Acme/Widget"]);
        r.run(&["config", "url.https://github.com/.insteadOf", "gh:"]);
        assert_eq!(remote_for(&r.dir, "acme/widget", GH), Ok("upstream".into()));
        assert_eq!(remote_for(&r.dir, "me/widget", GH), Ok("origin".into()));
        r.run(&[
            "remote",
            "add",
            "mirror",
            "https://me:secret@git.example.org/widget.git",
        ]);
        let other = remote_for(&r.dir, "x/y", GH).unwrap_err();
        let pair = |remote: &str, repo: &str| (remote.to_string(), repo.to_string());
        assert_eq!(
            other,
            vec![
                pair("mirror", "https://git.example.org/widget.git"),
                pair("origin", "me/widget"),
                pair("upstream", "Acme/Widget"),
            ]
        );
    }
}
