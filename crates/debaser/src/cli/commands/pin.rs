//! `debaser pin` (spec 014, research R5): shows, sets or clears the upstream
//! pin. A pin is resolved against the upstream remote and recorded only when
//! the remote provides it, so a build and a receiver can always fetch it.

use serde_json::json;

use crate::cli::args::Options;
use crate::cli::outcome::Outcome;
use crate::core::context::Context;
use crate::core::errors::{Error, Exit, Result};
use crate::core::patchlist::{self, PatchList, UpstreamPin, is_full_sha, is_tag_name};
use crate::git::git::{
    GitOpts, delete_ref, fetch, fetch_remote, first_line, git, git_with, is_ancestor, lines, rev_parse,
};
use crate::git::refs::{self, UPSTREAM_PIN};
use crate::run::base::{has_commit, is_commit_object};
use crate::run::r#where::refuse_while_running;

/// What a `pin` argument looks like, before asking the remote.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shape {
    /// A full commit: fetched directly.
    Full,
    /// A name that may be a tag; 4 to 39 hex digits may also be a short commit.
    Name { hex: bool },
    /// Never a tag or a commit (`#12`, `owner/repo#3`, whitespace).
    Refused,
}

fn shape(arg: &str) -> Shape {
    if is_full_sha(arg) {
        return Shape::Full;
    }
    if !is_tag_name(arg) || arg.contains('#') || arg.starts_with('-') {
        return Shape::Refused;
    }
    let hex = (4..40).contains(&arg.len()) && arg.bytes().all(|b| b.is_ascii_hexdigit());
    Shape::Name { hex }
}

/// `<remote>/<branch>`, the branch an unpinned build follows.
fn following(remote: &str, list: &PatchList) -> String {
    format!("{remote}/{}", list.upstream.branch)
}

/// The outcome every form ends with: its line, and the pin as `--json` shows it.
fn state(line: String, list: &PatchList, following: &str) -> Outcome {
    let pin = list
        .upstream
        .pin
        .as_ref()
        .map(|p| json!({ "commit": p.commit, "tag": p.tag }));
    Outcome {
        json: Some(json!({ "pin": pin, "following": following })),
        ..Outcome::new(Exit::Ok, vec![line])
    }
}

fn refused(arg: &str, list: &PatchList) -> Error {
    Error::msg(format!(
        "cannot pin \"{arg}\": pin takes a tag or a commit of {}",
        list.upstream.repo
    ))
}

fn cannot_provide(arg: &str, failed: &str) -> Error {
    Error::msg(format!("upstream cannot provide {arg}: {}", first_line(failed)))
}

pub fn run(ctx: &mut Context, o: &Options) -> Result<Outcome> {
    let mut list = ctx.list_of()?.clone();
    let arg = o.positionals.first().cloned();
    if o.clear && arg.is_some() {
        return Err(Error::Usage("pin takes a tag or a commit, or --clear, not both".into()));
    }
    let remote = ctx.upstream_remote()?;
    let name = following(&remote, &list);
    if !o.clear && arg.is_none() {
        let line = match &list.upstream.pin {
            Some(pin) => format!("pinned at {} on {name}", pin.named()),
            None => format!("following {name}"),
        };
        return Ok(state(line, &list, &name));
    }
    refuse_while_running(ctx)?;
    let Some(arg) = arg else {
        let line = if list.upstream.pin.take().is_some() {
            patchlist::save(&ctx.dir, &list)?;
            delete_ref(&ctx.repo, UPSTREAM_PIN);
            drop_tags(&ctx.repo, None);
            format!("cleared the pin; following {name}")
        } else {
            format!("not pinned; following {name}")
        };
        ctx.list = Some(list.clone());
        return Ok(state(line, &list, &name));
    };
    let resolved = resolve(ctx, &remote, &list, &arg);
    // Only the tag of the pin in force stays mirrored, whatever the outcome.
    let kept = match &resolved {
        Ok(pin) => pin.tag.clone(),
        Err(_) => list.upstream.pin.as_ref().and_then(|p| p.tag.clone()),
    };
    drop_tags(&ctx.repo, kept.as_deref());
    let pin = resolved?;
    let repo = &ctx.repo;
    git(repo, &["update-ref", UPSTREAM_PIN, &pin.commit]);
    let tracked = rev_parse(repo, &format!("refs/remotes/{name}"));
    let off = tracked.is_some_and(|t| !is_ancestor(repo, &pin.commit, &t));
    let line = format!(
        "pinned at {}{}",
        match &pin.tag {
            Some(tag) => format!("{tag} ({})", pin.commit),
            None => pin.commit.clone(),
        },
        if off {
            format!(" (not on {name})")
        } else {
            String::new()
        }
    );
    list.upstream.pin = Some(pin);
    patchlist::save(&ctx.dir, &list)?;
    ctx.list = Some(list.clone());
    Ok(state(line, &list, &name))
}

/// Resolves `arg` against the upstream remote (research R5): a full commit
/// fetched directly, a tag by name, a short commit among the tracked branch
/// and the tags; anything else is refused. Nothing is recorded here.
fn resolve(ctx: &Context, remote: &str, list: &PatchList, arg: &str) -> Result<UpstreamPin> {
    let repo = &ctx.repo;
    let hex = match shape(arg) {
        Shape::Refused => return Err(refused(arg, list)),
        Shape::Full => {
            // The tracked branch too, to tell whether the commit is on it.
            let _ = fetch_remote(repo, remote, &list.upstream.branch);
            // git does not ask the remote for a commit it already has, so a
            // local one must be on what upstream provides (clarification Q2).
            let local = has_commit(repo, arg);
            // Into a scratch ref: a refused pin leaves the pin in force and its ref alone.
            let failed = fetch(repo, remote, &format!("+{arg}:{CANDIDATE}"));
            delete_ref(repo, CANDIDATE);
            if let Some(failed) = failed {
                return Err(cannot_provide(arg, &failed));
            }
            if !is_commit_object(repo, arg) {
                return Err(cannot_provide(arg, "it names no commit"));
            }
            if local && !on_upstream(repo, remote, arg) {
                return Err(cannot_provide(arg, &format!("not on a branch or tag of {remote}")));
            }
            return Ok(UpstreamPin {
                commit: arg.to_string(),
                tag: None,
            });
        }
        Shape::Name { hex } => hex,
    };
    fetch_remote(repo, remote, &list.upstream.branch).map_err(|e| {
        let text = e.to_string();
        cannot_provide(arg, text.split_once(": ").map_or(text.as_str(), |(_, rest)| rest))
    })?;
    let tag_ref = format!("refs/tags/{arg}");
    let valid = git(repo, &["check-ref-format", &tag_ref]).success();
    let listed = valid.then(|| git(repo, &["ls-remote", "--tags", "--end-of-options", remote, &tag_ref]));
    if let Some(out) = &listed {
        if !out.success() {
            return Err(cannot_provide(arg, &out.stderr_text()));
        }
        if !out.stdout_text().trim().is_empty() {
            let local = refs::upstream_tag(arg);
            if let Some(failed) = fetch(repo, remote, &format!("+{tag_ref}:{local}")) {
                return Err(cannot_provide(arg, &failed));
            }
            let commit = rev_parse(repo, &local).ok_or_else(|| refused(arg, list))?;
            return Ok(UpstreamPin {
                commit,
                tag: Some(arg.to_string()),
            });
        }
    }
    if !hex {
        return Err(refused(arg, list));
    }
    // A short commit: among the tracked branch and the remote's tags only.
    if let Some(failed) = fetch_tags(repo, remote) {
        return Err(cannot_provide(arg, &failed));
    }
    let not_found = || {
        Error::msg(format!(
            "cannot find commit {arg} on {} or its tags; give the full commit",
            following(remote, list)
        ))
    };
    let commit = rev_parse(repo, arg).ok_or_else(not_found)?;
    let tracked = format!("refs/remotes/{remote}/{}", list.upstream.branch);
    if !contained(repo, &commit, &tracked) {
        return Err(not_found());
    }
    Ok(UpstreamPin { commit, tag: None })
}

/// Where a full commit is fetched before it is recorded: never
/// [`UPSTREAM_PIN`], which holds the pin in force.
const CANDIDATE: &str = "refs/debaser/upstream_pin_candidate";

/// Whether `commit` is on `branches` (a ref or a ref prefix) or a fetched
/// upstream tag.
fn contained(repo: &std::path::Path, commit: &str, branches: &str) -> bool {
    let tags = refs::upstream_tag("");
    let containing = git(
        repo,
        &[
            "for-each-ref",
            "--format=%(refname)",
            &format!("--contains={commit}"),
            branches,
            tags.trim_end_matches('/'),
        ],
    );
    containing.success() && !containing.stdout_text().trim().is_empty()
}

/// Mirrors upstream's tags as they are now: a tag deleted upstream no longer
/// vouches for a commit.
fn fetch_tags(repo: &std::path::Path, remote: &str) -> Option<String> {
    drop_tags(repo, None);
    fetch(repo, remote, &format!("+refs/tags/*:{}", refs::upstream_tag("*")))
}

/// Deletes the mirrored upstream tags but `keep`, so they never pile up.
fn drop_tags(repo: &std::path::Path, keep: Option<&str>) {
    drop_refs(repo, &refs::upstream_tag(""), keep.map(refs::upstream_tag));
}

/// Deletes the refs under `prefix` but `keep`.
fn drop_refs(repo: &std::path::Path, prefix: &str, keep: Option<String>) {
    let listed = git(repo, &["for-each-ref", "--format=%(refname)", prefix]);
    let deletes: String = lines(&listed.stdout_text())
        .into_iter()
        .filter(|r| Some(r) != keep.as_ref())
        .map(|r| format!("delete {r}\n"))
        .collect();
    if !deletes.is_empty() {
        git_with(
            repo,
            &["update-ref", "--stdin"],
            &GitOpts {
                stdin: Some(deletes.into_bytes()),
                ..GitOpts::default()
            },
        );
    }
}

/// Where upstream's branches are mirrored while a full commit is checked,
/// then deleted: the user's remote-tracking refs are never touched, and two
/// `pin` commands never share it.
fn heads() -> String {
    format!("refs/debaser/upstream_heads_{}/", std::process::id())
}

/// Whether a full commit the clone already has is on what upstream provides
/// now: any of its branches or tags (FR-002: off the tracked branch is fine).
/// Branches and tags deleted upstream vouch for nothing.
fn on_upstream(repo: &std::path::Path, remote: &str, commit: &str) -> bool {
    let heads = heads();
    drop_refs(repo, &heads, None);
    let _ = fetch(repo, remote, &format!("+refs/heads/*:{heads}*"));
    let _ = fetch_tags(repo, remote);
    let found = contained(repo, commit, &heads);
    drop_refs(repo, &heads, None);
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_full_commit_a_name_a_short_commit_and_refused_forms() {
        assert_eq!(shape(&"a".repeat(40)), Shape::Full);
        assert_eq!(shape("v1.2.3"), Shape::Name { hex: false });
        assert_eq!(shape("main"), Shape::Name { hex: false });
        assert_eq!(shape("deadbeef"), Shape::Name { hex: true });
        assert_eq!(shape("3f2a"), Shape::Name { hex: true });
        assert_eq!(shape("3f2"), Shape::Name { hex: false });
        // Upper case or 40 digits that aren't lowercase are names, never full commits.
        assert_eq!(shape(&"A".repeat(40)), Shape::Name { hex: false });
        for refused in ["#12", "acme/widget#3", "a b", "", "--x"] {
            assert_eq!(shape(refused), Shape::Refused, "{refused:?}");
        }
    }
}
