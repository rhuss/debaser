//! The checks `build` and `rebase` make before they change anything (port of
//! `src/run/preflight.ts` and `preflight` of `src/run/build.ts`).

use crate::core::context::Context;
use crate::core::errors::{Error, Result};
use crate::core::patchlist::Source;
use crate::git::remotes::{Direction, remote_target, repository_of, same_repository};
use crate::plugins::sources::parse::display;
use crate::publish::target::destination_problem;

/// Why own branches can't be rebased or pushed: no origin, or origin pushes to
/// upstream (compared by repository, however the URLs are spelled).
pub fn fork_problem(ctx: &Context) -> Result<Option<&'static str>> {
    let list = ctx.list_of()?;
    let snap = ctx.snapshot()?;
    if !snap.has_remote("origin") {
        return Ok(Some("there is no origin remote"));
    }
    // `git push origin` pushes to every push URL: none of them may be upstream.
    let pushes: Vec<String> = snap
        .remote_urls("origin", true)
        .iter()
        .filter(|l| !l.is_empty())
        .map(|u| repository_of(u))
        .collect();
    let remote = ctx.upstream_remote()?;
    let upstream =
        (snap.has_remote(&remote) && remote != "origin").then(|| remote_target(snap, &remote, Direction::Fetch));
    let to_upstream = pushes
        .iter()
        .any(|push| upstream.as_ref() == Some(push) || same_repository(&list.upstream.repo, push));
    Ok(to_upstream.then_some("origin pushes to upstream"))
}

/// The checks `build` and `rebase` share; returns the upstream remote.
pub fn preflight(ctx: &Context, push: bool) -> Result<String> {
    let list = ctx.list_of()?;
    // The run resets the integration branch and replaces its backup, so neither may be a patch.
    let owned = [list.branch.clone(), format!("{}-prev", list.branch)];
    let taken = list
        .patches
        .iter()
        .find(|p| matches!(p.effective_source().as_ref(), Source::Branch { name } if owned.contains(name)));
    if let Some(taken) = taken {
        return Err(Error::explained(
            format!(
                "the patch {} is a branch debaser resets ({}); rename it or set another branch",
                display(&taken.source),
                owned.join(", ")
            ),
            Vec::new(),
        ));
    }
    let remote = ctx.upstream_remote()?;
    if !ctx.snapshot()?.has_remote(&remote) {
        return Err(Error::explained(
            format!("no {remote} remote to fetch upstream from"),
            vec![format!("  add it: git remote add {remote} <url>")],
        ));
    }
    // The destinations decide, not the names: origin may fetch upstream and push to the fork.
    if push && fork_problem(ctx)?.is_some() {
        return Err(Error::explained(
            "--push needs an origin remote of your own, apart from upstream; nothing was changed",
            Vec::new(),
        ));
    }
    publish_preflight(ctx)?;
    Ok(remote)
}

/// Refuses a publish target that is the upstream branch, or the integration
/// branch `--push` force-pushes, by name or by where its remote pushes
/// (FR-002), before `build`, `rebase`, `continue` or `publish` change
/// anything. Without a publish target there is nothing to check.
pub fn publish_preflight(ctx: &Context) -> Result<()> {
    let list = ctx.list_of()?;
    if list.publish.is_none() {
        return Ok(());
    }
    let remote = ctx.upstream_remote()?;
    match destination_problem(&ctx.home, list, &remote) {
        Some(problem) => Err(Error::explained(format!("{problem}; nothing was changed"), Vec::new())),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ask::NoTerminalAsker;
    use crate::cli::output::Output;
    use crate::core::patchlist::{Patch, Upstream, create};
    use crate::core::paths::Env;
    use crate::git::git::tests::Repo;
    use std::sync::OnceLock;

    fn context(repo: &Repo) -> Context {
        let mut ctx = Context::new(
            repo.dir.clone(),
            repo.dir.join(".git/debaser"),
            Env::new(),
            Output::capture().0,
            Box::new(NoTerminalAsker {
                offers_trust_recipe: false,
            }),
        );
        ctx.list = Some(create(Upstream {
            repo: "acme/widget".into(),
            remote: "upstream".into(),
            branch: "main".into(),
            pin: None,
        }));
        ctx
    }

    fn message(e: Error) -> (String, Vec<String>) {
        (e.to_string(), e.lines().to_vec())
    }

    #[test]
    fn a_run_needs_the_upstream_remote_and_no_patch_on_the_branches_it_resets() {
        let repo = Repo::new("preflight");
        let mut ctx = context(&repo);
        assert_eq!(
            message(preflight(&ctx, false).unwrap_err()),
            (
                "no upstream remote to fetch upstream from".to_string(),
                vec!["  add it: git remote add upstream <url>".to_string()]
            )
        );
        repo.run(&["remote", "add", "upstream", "https://github.com/acme/widget.git"]);
        // A new command reads the remotes afresh.
        ctx.snapshot = OnceLock::new();
        assert_eq!(preflight(&ctx, false).unwrap(), "upstream");
        ctx.list.as_mut().unwrap().patches.push(Patch {
            source: Source::Branch {
                name: "debaser-prev".into(),
            },
            description: String::new(),
            added: "2026-12-03".into(),
            substitution: None,
            pin: None,
            acceptance: None,
        });
        assert_eq!(
            preflight(&ctx, false).unwrap_err().to_string(),
            "the patch debaser-prev is a branch debaser resets (debaser, debaser-prev); rename it or set another branch"
        );
    }

    #[test]
    fn push_needs_an_origin_of_ones_own_however_its_urls_are_spelled() {
        let repo = Repo::new("preflight-push");
        repo.run(&["remote", "add", "upstream", "https://github.com/acme/widget.git"]);
        let mut ctx = context(&repo);
        assert_eq!(fork_problem(&ctx).unwrap(), Some("there is no origin remote"));
        let refused = "--push needs an origin remote of your own, apart from upstream; nothing was changed";
        assert_eq!(preflight(&ctx, true).unwrap_err().to_string(), refused);
        repo.run(&["remote", "add", "origin", "https://github.com/me/widget.git"]);
        // A new command reads the remotes afresh.
        ctx.snapshot = OnceLock::new();
        assert_eq!(fork_problem(&ctx).unwrap(), None);
        assert_eq!(preflight(&ctx, true).unwrap(), "upstream");
        // A second push URL that is upstream, spelled the ssh way.
        repo.run(&[
            "remote",
            "set-url",
            "--add",
            "--push",
            "origin",
            "https://github.com/me/widget.git",
        ]);
        repo.run(&[
            "remote",
            "set-url",
            "--add",
            "--push",
            "origin",
            "git@github.com:acme/widget.git",
        ]);
        ctx.snapshot = OnceLock::new();
        assert_eq!(fork_problem(&ctx).unwrap(), Some("origin pushes to upstream"));
        assert_eq!(preflight(&ctx, true).unwrap_err().to_string(), refused);
    }

    #[test]
    fn a_publish_target_that_names_or_pushes_to_upstream_is_refused_before_anything_changes() {
        use crate::core::patchlist::PublishTarget;
        let repo = Repo::new("preflight-publish");
        repo.run(&["remote", "add", "upstream", "https://github.com/acme/widget.git"]);
        repo.run(&["remote", "add", "origin", "https://github.com/me/widget.git"]);
        let mut ctx = context(&repo);
        // No target: nothing to check.
        assert!(publish_preflight(&ctx).is_ok());
        let target = |remote: Option<&str>, branch: &str| {
            Some(PublishTarget {
                remote: remote.map(String::from),
                branch: branch.into(),
            })
        };
        ctx.list.as_mut().unwrap().publish = target(Some("upstream"), "main");
        assert_eq!(
            publish_preflight(&ctx).unwrap_err().to_string(),
            "publish target upstream/main is the upstream branch; nothing was changed"
        );
        // `build` refuses it in its preflight too.
        assert_eq!(
            preflight(&ctx, false).unwrap_err().to_string(),
            "publish target upstream/main is the upstream branch; nothing was changed"
        );
        ctx.list.as_mut().unwrap().publish = target(None, "debaser");
        assert_eq!(
            publish_preflight(&ctx).unwrap_err().to_string(),
            "publish target origin/debaser is the integration branch, which --push force-pushes; nothing was changed"
        );
        // A remote named anything whose push URL is upstream.
        repo.run(&["remote", "add", "downstream", "git@github.com:acme/widget.git"]);
        ctx.snapshot = OnceLock::new();
        ctx.list.as_mut().unwrap().publish = target(Some("downstream"), "main");
        assert!(
            publish_preflight(&ctx)
                .unwrap_err()
                .to_string()
                .ends_with("downstream pushes to the upstream repository; nothing was changed")
        );
        ctx.list.as_mut().unwrap().publish = target(Some("downstream"), "release");
        assert!(publish_preflight(&ctx).is_ok());
        assert_eq!(preflight(&ctx, false).unwrap(), "upstream");
    }
}
