//! `debaser pin` (spec 014, research R5): shows, sets or clears the upstream
//! pin. A pin is resolved against the upstream remote and recorded only when
//! the remote provides it, so a build and a receiver can always fetch it.

use serde_json::json;

use crate::cli::args::Options;
use crate::cli::outcome::Outcome;
use crate::core::context::Context;
use crate::core::errors::{Error, Exit, Result};
use crate::core::patchlist::{self, PatchList, UpstreamPin, is_full_sha, is_tag_name};
use crate::core::text::visible;
use crate::git::git::{
    delete_ref, failure, fetch, fetch_remote, first_line, git, has_commit, is_ancestor, is_commit_object, lines,
    rev_parse,
};
use crate::git::refs::{self, UPSTREAM_PIN};
use crate::git::upstream::{CANDIDATE, Provides, contained, drop_tags, fetch_tags, on_upstream};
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
            // The ref goes before the list is saved: a deletion that fails
            // (its `.lock` exists, say) leaves the pin in force on disk, so
            // a later `--clear` retries both instead of skipping the
            // cleanup because the list is already unpinned.
            let out = delete_ref(&ctx.repo, UPSTREAM_PIN);
            if !out.success() {
                return Err(Error::msg(format!(
                    "cannot delete {UPSTREAM_PIN}: {}",
                    first_line(&failure(&out, "git update-ref"))
                )));
            }
            drop_tags(&ctx.repo, None);
            patchlist::save_pin(&ctx.dir, None)?;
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
    // The ref is what protects the new pin from garbage collection; when it
    // cannot be written (its `.lock` exists, say) nothing is recorded, so
    // the pin and the ref stay as they were and the command can run again.
    let updated = git(repo, &["update-ref", UPSTREAM_PIN, &pin.commit]);
    if !updated.success() {
        return Err(Error::msg(format!(
            "cannot update {UPSTREAM_PIN}: {}",
            first_line(&failure(&updated, "git update-ref"))
        )));
    }
    let tracked = rev_parse(repo, &format!("refs/remotes/{name}"));
    let off = tracked.is_some_and(|t| !is_ancestor(repo, &pin.commit, &t));
    let line = format!(
        "pinned at {}{}",
        match &pin.tag {
            // The tag can come from outside (a shared file), so it shows made visible.
            Some(tag) => format!("{} ({})", visible(tag), pin.commit),
            None => pin.commit.clone(),
        },
        if off {
            format!(" (not on {name})")
        } else {
            String::new()
        }
    );
    patchlist::save_pin(&ctx.dir, Some(&pin))?;
    list.upstream.pin = Some(pin);
    ctx.list = Some(list.clone());
    Ok(state(line, &list, &name))
}

/// Resolves `arg` against the upstream remote (research R5): a full commit
/// fetched directly, a tag by name, a short commit among the tracked branch
/// and the tags; anything else is refused. Nothing is recorded here.
///
/// The tag lookup asks the remote directly (`ls-remote`), so a tag pins even
/// while upstream's tracked branch is gone; only the short-commit lookup
/// needs the branch (FR-002). The tag path still fetches the tracked branch,
/// ignoring its failure as the full-commit path does, so the caller's
/// '(not on <branch>)' annotation reads a fresh tracking ref.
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
            if local {
                match on_upstream(repo, remote, arg) {
                    Provides::Yes => {}
                    Provides::No => {
                        return Err(cannot_provide(arg, &format!("not on a branch or tag of {remote}")));
                    }
                    // Upstream could not be asked: its fetch failure
                    // surfaces, never the content verdict a dead probe
                    // would fake.
                    Provides::Unreachable(failed) => return Err(cannot_provide(arg, &failed)),
                }
            }
            return Ok(UpstreamPin {
                commit: arg.to_string(),
                tag: None,
            });
        }
        Shape::Name { hex } => hex,
    };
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
            // The tracked branch too, for the '(not on <branch>)' annotation
            // the caller prints; a fetch that fails is ignored, so a tag
            // still pins while the tracked branch is gone (FR-002).
            let _ = fetch_remote(repo, remote, &list.upstream.branch);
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
    // A short commit: among the tracked branch and the remote's tags only,
    // never a local ref name. git's candidates for the prefix, kept when
    // they name a commit object one of them contains; several matches are
    // refused rather than guessed at.
    fetch_remote(repo, remote, &list.upstream.branch).map_err(|e| {
        let text = e.to_string();
        cannot_provide(arg, text.split_once(": ").map_or(text.as_str(), |(_, rest)| rest))
    })?;
    if let Some(failed) = fetch_tags(repo, remote) {
        return Err(cannot_provide(arg, &failed));
    }
    let tracked = format!("refs/remotes/{remote}/{}", list.upstream.branch);
    let not_found = || {
        // The branch can come from outside (a shared file), so it shows made visible.
        Error::msg(format!(
            "cannot find commit {arg} on {} or its tags; give the full commit",
            visible(&following(remote, list))
        ))
    };
    let ambiguous = || {
        Error::msg(format!(
            "cannot find commit {arg} on {} or its tags: several commits match; give the full commit",
            visible(&following(remote, list))
        ))
    };
    let candidates: Vec<String> = lines(&git(repo, &["rev-parse", &format!("--disambiguate={arg}")]).stdout_text())
        .into_iter()
        .filter(|id| is_commit_object(repo, id) && contained(repo, id, &tracked))
        // Two witnesses are all the refusal needs, so a very short prefix on
        // a large upstream stops checking at two objects.
        .take(2)
        .collect();
    match candidates.as_slice() {
        [] => Err(not_found()),
        [one] => Ok(UpstreamPin {
            commit: one.to_string(),
            tag: None,
        }),
        _ => Err(ambiguous()),
    }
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
