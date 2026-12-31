//! The publish target of a patch list (FR-001, FR-002, FR-016): its remote
//! and branch, and the destinations a publish must never push to.

use std::path::Path;

use crate::core::errors::Error;
use crate::core::patchlist::{PatchList, PublishTarget};
use crate::core::paths::Paths;
use crate::git::remotes::{Direction, repository_of, resolved_urls, same_repository};

/// The remote a target names when it names none.
pub const DEFAULT_REMOTE: &str = "origin";

impl PublishTarget {
    /// The remote publish commits are pushed to: the one written, else `origin`.
    pub fn remote(&self) -> &str {
        self.remote.as_deref().unwrap_or(DEFAULT_REMOTE)
    }

    /// `<remote>/<branch>`, as messages name the target.
    pub fn display(&self) -> String {
        format!("{}/{}", self.remote(), self.branch)
    }

    /// The remote-tracking ref the published head is fetched to.
    pub fn tracking_ref(&self) -> String {
        format!("refs/remotes/{}/{}", self.remote(), self.branch)
    }
}

/// The usage error for `asked` (`--publish` on `build`, or the `publish`
/// command) when the patch list in `dir` has no publish target (FR-004, FR-008).
pub fn no_target(dir: &Path, asked: &str) -> Error {
    Error::Usage(format!(
        "{asked} needs a publish target in {} (\"publish\": {{\"remote\": ..., \"branch\": ...}})",
        Paths::new(dir).patch_list().display()
    ))
}

/// The repositories `remote` goes to in `direction`, as [`repository_of`]
/// reads the URLs git resolves ([`resolved_urls`], which the publish itself
/// fetches from and pushes to).
fn repositories(repo: &Path, remote: &str, direction: Direction) -> Vec<String> {
    resolved_urls(repo, remote, direction)
        .iter()
        .map(|u| repository_of(u))
        .collect()
}

/// Why the list's publish target must not be published to, or `None` (FR-002):
/// it is the upstream branch, or the integration branch that `--push`
/// force-pushes. The names decide first (the upstream remote and branch, or
/// `origin` and the integration branch); then the destinations, however the
/// remotes are called and their URLs spelled: a publish remote that pushes to
/// the upstream repository counts as upstream, one that pushes where `origin`
/// pushes counts as origin. The URLs are the ones git resolves in `repo`
/// (`insteadOf` and `pushInsteadOf` applied), where the publish really goes.
/// `upstream_remote` is the remote upstream is fetched from, as resolved for
/// the command.
pub fn destination_problem(repo: &Path, list: &PatchList, upstream_remote: &str) -> Option<String> {
    let target = list.publish.as_ref()?;
    let (remote, branch) = (target.remote(), target.branch.as_str());
    let shown = target.display();
    let upstream_branch = branch == list.upstream.branch;
    let integration_branch = branch == list.branch;
    if upstream_branch && remote == upstream_remote {
        return Some(format!("publish target {shown} is the upstream branch"));
    }
    if integration_branch && remote == DEFAULT_REMOTE {
        return Some(format!(
            "publish target {shown} is the integration branch, which --push force-pushes"
        ));
    }
    let pushes = repositories(repo, remote, Direction::Push);
    if list
        .patches
        .iter()
        .filter_map(|p| p.substitution.as_ref())
        .any(|copy| copy.branch == branch && pushes.contains(&repository_of(&copy.fork)))
    {
        return Some(format!("publish target {shown} is a substitute branch"));
    }
    if upstream_branch {
        let upstream = repositories(repo, upstream_remote, Direction::Fetch);
        let to_upstream = pushes
            .iter()
            .any(|push| upstream.contains(push) || same_repository(&list.upstream.repo, push));
        if to_upstream {
            return Some(format!(
                "publish target {shown} is the upstream branch: {remote} pushes to the upstream repository"
            ));
        }
    }
    if integration_branch && remote != DEFAULT_REMOTE {
        let origin = repositories(repo, DEFAULT_REMOTE, Direction::Push);
        if pushes.iter().any(|push| origin.contains(push)) {
            return Some(format!(
                "publish target {shown} is the integration branch, which --push force-pushes: {remote} pushes where origin does"
            ));
        }
    }
    None
}

/// The publish branch when the publish remote pushes where `origin` does
/// (where own branches are pushed): the rebase phase must never rebase or push
/// that branch (FR-016). `None` without a target, or for one elsewhere. The
/// URLs are the ones git resolves in `repo`, as for [`destination_problem`].
pub fn published_own_branch<'a>(repo: &Path, list: &'a PatchList) -> Option<&'a str> {
    let target = list.publish.as_ref()?;
    let origin = repositories(repo, DEFAULT_REMOTE, Direction::Push);
    repositories(repo, target.remote(), Direction::Push)
        .iter()
        .any(|push| origin.contains(push))
        .then_some(target.branch.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::patchlist::{Upstream, create};
    use crate::git::git::tests::Repo;

    fn list(remote: Option<&str>, branch: &str) -> PatchList {
        let mut l = create(Upstream {
            repo: "acme/widget".into(),
            remote: "upstream".into(),
            branch: "main".into(),
            pin: None,
        });
        l.publish = Some(PublishTarget {
            remote: remote.map(String::from),
            branch: branch.into(),
        });
        l
    }

    fn problem(repo: &Repo, l: &PatchList) -> Option<String> {
        destination_problem(&repo.dir, l, "upstream")
    }

    #[test]
    fn the_remote_defaults_to_origin_and_the_target_reads_remote_slash_branch() {
        let t = PublishTarget {
            remote: None,
            branch: "main".into(),
        };
        assert_eq!((t.remote(), t.display().as_str()), ("origin", "origin/main"));
        assert_eq!(t.tracking_ref(), "refs/remotes/origin/main");
        let t = PublishTarget {
            remote: Some("downstream".into()),
            branch: "release/1".into(),
        };
        assert_eq!(t.display(), "downstream/release/1");
    }

    #[test]
    fn the_published_branch_is_an_own_branch_only_where_origin_pushes() {
        let repo = Repo::new("target-own");
        repo.run(&["remote", "add", "origin", "https://github.com/me/widget.git"]);
        repo.run(&["remote", "add", "downstream", "https://github.com/team/widget.git"]);
        repo.run(&["remote", "add", "mirror", "git@github.com:me/widget.git"]);
        assert_eq!(published_own_branch(&repo.dir, &list(None, "release")), Some("release"));
        assert_eq!(
            published_own_branch(&repo.dir, &list(Some("mirror"), "release")),
            Some("release")
        );
        assert_eq!(
            published_own_branch(&repo.dir, &list(Some("downstream"), "release")),
            None
        );
        let mut none = list(None, "release");
        none.publish = None;
        assert_eq!(published_own_branch(&repo.dir, &none), None);
    }

    #[test]
    fn names_alone_refuse_upstream_and_the_integration_branch() {
        let repo = Repo::new("target-names");
        repo.run(&["remote", "add", "upstream", "https://github.com/acme/widget.git"]);
        repo.run(&["remote", "add", "origin", "https://github.com/me/widget.git"]);
        assert_eq!(
            problem(&repo, &list(Some("upstream"), "main")).as_deref(),
            Some("publish target upstream/main is the upstream branch")
        );
        assert_eq!(
            problem(&repo, &list(None, "debaser")).as_deref(),
            Some("publish target origin/debaser is the integration branch, which --push force-pushes")
        );
        // A target with no list target, or a fine one, has no problem.
        let mut none = list(None, "main");
        none.publish = None;
        assert_eq!(problem(&repo, &none), None);
        assert_eq!(problem(&repo, &list(None, "main")), None);
        assert_eq!(problem(&repo, &list(Some("upstream"), "release")), None);
    }

    #[test]
    fn a_name_that_is_no_configured_remote_is_compared_as_the_path_git_pushes_to() {
        let repo = Repo::new("target-path");
        repo.run(&["remote", "add", "upstream", "srv/upstream.git"]);
        repo.run(&["remote", "add", "origin", "srv/widget.git"]);
        assert_eq!(
            problem(&repo, &list(Some("srv/widget.git"), "debaser")).as_deref(),
            Some(
                "publish target srv/widget.git/debaser is the integration branch, which --push force-pushes: srv/widget.git pushes where origin does"
            )
        );
        assert!(
            problem(&repo, &list(Some("srv/upstream"), "main"))
                .is_some_and(|p| p.ends_with("pushes to the upstream repository"))
        );
        assert_eq!(problem(&repo, &list(Some("srv/downstream.git"), "debaser")), None);
        assert_eq!(
            published_own_branch(&repo.dir, &list(Some("srv/widget"), "release")),
            Some("release")
        );
    }

    #[test]
    fn destinations_decide_however_the_remote_is_called_and_its_urls_spelled() {
        let repo = Repo::new("target-destinations");
        repo.run(&["remote", "add", "upstream", "https://github.com/acme/widget.git"]);
        repo.run(&["remote", "add", "origin", "https://github.com/me/widget.git"]);
        // A remote named anything that pushes to upstream, spelled the ssh way.
        repo.run(&["remote", "add", "shipping", "https://github.com/team/widget.git"]);
        repo.run(&[
            "remote",
            "set-url",
            "--add",
            "--push",
            "shipping",
            "https://github.com/team/widget.git",
        ]);
        assert_eq!(problem(&repo, &list(Some("shipping"), "main")), None);
        repo.run(&[
            "remote",
            "set-url",
            "--add",
            "--push",
            "shipping",
            "git@github.com:acme/widget.git",
        ]);
        assert_eq!(
            problem(&repo, &list(Some("shipping"), "main")).as_deref(),
            Some("publish target shipping/main is the upstream branch: shipping pushes to the upstream repository")
        );
        // Another branch of upstream is not the upstream branch.
        assert_eq!(problem(&repo, &list(Some("shipping"), "release")), None);
        // A remote that pushes where origin does, with the integration branch.
        repo.run(&["remote", "add", "mine", "git@github.com:Me/Widget.git"]);
        assert_eq!(
            problem(&repo, &list(Some("mine"), "debaser")).as_deref(),
            Some(
                "publish target mine/debaser is the integration branch, which --push force-pushes: mine pushes where origin does"
            )
        );
        assert_eq!(problem(&repo, &list(Some("mine"), "main")), None);
        // Upstream by its own repository name, without an upstream remote to compare with.
        repo.run(&["remote", "add", "elsewhere", "ssh://git@github.com:22/acme/widget"]);
        assert!(
            problem(&repo, &list(Some("elsewhere"), "main"))
                .is_some_and(|p| p.starts_with("publish target elsewhere/main is the upstream branch"))
        );
    }

    /// The guards look where a push really goes, as the publish itself does:
    /// `pushInsteadOf` and `insteadOf` rewrite a configured URL (FR-002, FR-016).
    #[test]
    fn the_guards_follow_push_url_rewrites_as_the_publish_does() {
        let repo = Repo::new("target-rewrites");
        repo.run(&["remote", "add", "upstream", "https://github.com/acme/widget.git"]);
        repo.run(&["remote", "add", "origin", "https://github.com/me/widget.git"]);
        repo.run(&["remote", "add", "shipping", "https://github.com/team/widget.git"]);
        assert_eq!(problem(&repo, &list(Some("shipping"), "main")), None);
        let pushes = |name: &str| resolved_urls(&repo.dir, name, Direction::Push);
        assert_eq!(pushes("shipping"), ["https://github.com/team/widget.git"]);
        // Pushes to team/ go to acme/: the upstream repository.
        repo.run(&[
            "config",
            "url.git@github.com:acme/.pushInsteadOf",
            "https://github.com/team/",
        ]);
        assert_eq!(pushes("shipping"), ["git@github.com:acme/widget.git"]);
        assert_eq!(
            problem(&repo, &list(Some("shipping"), "main")).as_deref(),
            Some("publish target shipping/main is the upstream branch: shipping pushes to the upstream repository")
        );
        // Rewritten to where origin pushes, with the integration branch.
        repo.run(&["remote", "add", "mine", "https://example.com/me/widget.git"]);
        assert_eq!(problem(&repo, &list(Some("mine"), "debaser")), None);
        repo.run(&[
            "config",
            "url.https://github.com/me/.insteadOf",
            "https://example.com/me/",
        ]);
        assert!(
            problem(&repo, &list(Some("mine"), "debaser"))
                .is_some_and(|p| p.ends_with("mine pushes where origin does"))
        );
        assert_eq!(
            published_own_branch(&repo.dir, &list(Some("mine"), "release")),
            Some("release")
        );
        // A name that is no configured remote is where git pushes: the name itself.
        assert_eq!(pushes("srv/elsewhere.git"), ["srv/elsewhere.git"]);
    }
}
