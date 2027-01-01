//! `debaser add` (port of `src/cli/commands/add.ts`): appends a patch, or
//! inserts it next to the one `--after` or `--before` names (spec 003, FR-003,
//! FR-004), creating the patch list on the first `add` (FR-001a).

use crate::cli::args::Options;
use crate::cli::commands::list::ordered;
use crate::cli::outcome::Outcome;
use crate::core::clock;
use crate::core::context::Context;
use crate::core::errors::{Error, Exit, Result};
use crate::core::order::{At, insert_at, resolve_ref};
use crate::core::patchlist::{self, Patch, PatchList, Source, Upstream, create, is_full_sha, is_repo_name};
use crate::core::text::{js_space, js_trim};
use crate::git::git::{git, rev_parse, valid_branch_name};
use crate::git::remotes::repository_of;
use crate::github::gh::{pr_info, strip_area};
use crate::plugins::sources::fork_branch::url_problem;
use crate::plugins::sources::parse::{display, parse, same_source, source_key};
use crate::run::r#where::refuse_while_running;

/// Today's date as `add` and `remove` record it.
pub fn today() -> String {
    clock::now_iso()[..10].to_string()
}

/// A source named on the command line, checked: no credentials in URLs, a
/// valid branch name. Returns the source and how it is shown.
pub fn named(ctx: &Context, arg: Option<&str>, upstream_repo: &str) -> Result<(Source, String)> {
    let Some(arg) = arg else {
        return Err(Error::Usage("name the patch source".into()));
    };
    let source = parse(arg, upstream_repo)?;
    if let Source::ForkBranch { url: Some(url), .. } = &source
        && let Some(problem) = url_problem(url)
    {
        return Err(Error::msg(problem));
    }
    if let Source::Branch { name } = &source
        && !valid_branch_name(&ctx.repo, name)
    {
        return Err(Error::msg(format!(
            "{arg} is neither a PR, another repository's branch nor a valid branch name"
        )));
    }
    let shown = display(&source);
    Ok((source, shown))
}

/// The patch list, created on the first `add` from the `upstream` remote or `--upstream` (FR-001a).
fn bootstrap(ctx: &Context, upstream_option: Option<&str>) -> Result<PatchList> {
    if let Some(list) = &ctx.list {
        return Ok(list.clone());
    }
    let remote = "upstream";
    let has = ctx.snapshot()?.has_remote(remote);
    if let Some(repo) = upstream_option
        && !is_repo_name(repo)
    {
        return Err(Error::Usage("--upstream must be owner/repo".into()));
    }
    let repo = match upstream_option.filter(|r| !r.is_empty()) {
        Some(repo) => repo.to_string(),
        None => {
            if !has {
                return Err(Error::explained(
                    "there is no upstream remote to take the upstream repository from",
                    vec![
                        "  add it: git remote add upstream https://github.com/<owner>/<repo>.git".into(),
                        "  or name it: debaser add <source> --upstream <owner>/<repo>".into(),
                        "    (upstream commits are then fetched from origin; when origin is a fork, add the upstream remote instead)".into(),
                    ],
                ));
            }
            let url = git(&ctx.repo, &["remote", "get-url", remote]).stdout_text();
            let full = repository_of(&url);
            let parts: Vec<&str> = full.split('/').collect();
            parts[parts.len().saturating_sub(2)..].join("/")
        }
    };
    Ok(create(Upstream {
        repo,
        remote: remote.into(),
        branch: if has {
            default_branch(ctx, remote)
        } else {
            "main".into()
        },
        pin: None,
    }))
}

/// The remote's default branch: its recorded HEAD, else what it advertises, else `main`.
fn default_branch(ctx: &Context, remote: &str) -> String {
    let known = git(
        &ctx.repo,
        &[
            "symbolic-ref",
            "--quiet",
            "--short",
            &format!("refs/remotes/{remote}/HEAD"),
        ],
    );
    if known.success() {
        let text = known.stdout_text();
        let name = js_trim(&text);
        return name.get(remote.len() + 1..).unwrap_or("").to_string();
    }
    let advertised = git(&ctx.repo, &["ls-remote", "--symref", remote, "HEAD"]).stdout_text();
    advertised_head(&advertised).unwrap_or_else(|| "main".into())
}

/// The branch in `ref: refs/heads/<branch>\tHEAD` (`/ref: refs\/heads\/(\S+)\s+HEAD/`).
fn advertised_head(text: &str) -> Option<String> {
    let mut rest = text;
    while let Some(at) = rest.find("ref: refs/heads/") {
        let after = &rest[at + "ref: refs/heads/".len()..];
        let name_len = after.find(js_space).unwrap_or(after.len());
        let (name, tail) = after.split_at(name_len);
        let gap = tail.len() - tail.trim_start_matches(js_space).len();
        if !name.is_empty() && gap > 0 && tail[gap..].starts_with("HEAD") {
            return Some(name.to_string());
        }
        rest = &rest[at + 1..];
    }
    None
}

/// `text` with runs of whitespace as one space, trimmed (`replace(/\s+/g, " ").trim()`).
fn one_line(text: &str) -> String {
    let mut out = String::new();
    let mut space = false;
    for c in text.chars() {
        if js_space(c) {
            space = true;
            continue;
        }
        if space && !out.is_empty() {
            out.push(' ');
        }
        space = false;
        out.push(c);
    }
    out
}

/// Saves `list` with `patch` next to the one `at` names, or at its end. A
/// patch list that is there only gets the new entry; the first `add` writes
/// a new one.
fn save(ctx: &Context, list: &mut PatchList, patch: Patch, at: Option<At>) -> Result<()> {
    let end = At::Before(list.patches.len());
    let next = insert_at(&list.patches, patch.clone(), at.unwrap_or(end));
    if ctx.list.is_some() {
        let place = next.iter().position(|p| *p == patch).unwrap_or(list.patches.len());
        patchlist::save_added(&ctx.dir, &list.patches, &patch, place)?;
        list.patches = next;
        return Ok(());
    }
    list.patches = next;
    patchlist::save(&ctx.dir, list)
}

pub fn run(ctx: &mut Context, o: &Options) -> Result<Outcome> {
    if o.after.is_some() && o.before.is_some() {
        return Err(Error::Usage("--after and --before can't be used together".into()));
    }
    // Placing a patch changes the merge order a stopped run planned with (spec 003, FR-022).
    if o.after.is_some() || o.before.is_some() {
        refuse_while_running(ctx)?;
    }
    let mut list = bootstrap(ctx, o.upstream.as_deref())?;
    let (source, shown) = named(ctx, o.positionals.first().map(String::as_str), &list.upstream.repo)?;
    // The reference is checked before anything asks GitHub.
    let r#ref = |a: &str| resolve_ref(&list.patches, a, &list.upstream.repo);
    let at = match (&o.after, &o.before) {
        (Some(after), _) => Some(At::After(r#ref(after)?)),
        (None, Some(before)) => Some(At::Before(r#ref(before)?)),
        (None, None) => None,
    };
    let mut description = o.description.clone().or_else(|| o.positionals.get(1).cloned());
    if list.patches.iter().any(|p| same_source(&p.source, &source)) {
        return Err(Error::msg(format!("{shown} is already in the list")));
    }
    // debaser resets the integration branch and replaces its backup on every run.
    let owned = [list.branch.clone(), format!("{}-prev", list.branch)];
    if let Source::Branch { name } = &source
        && owned.contains(name)
    {
        return Err(Error::msg(format!(
            "{shown} is a branch debaser resets ({}); rename it or set another branch",
            owned.join(", ")
        )));
    }
    let pin = match &o.pin {
        None => None,
        Some(given) => {
            let sha = rev_parse(&ctx.repo, given);
            if sha.is_none() && !is_full_sha(given) {
                return Err(Error::msg(format!(
                    "--pin needs a commit: {given} is not one known here (fetch it first)"
                )));
            }
            Some(sha.unwrap_or_else(|| given.clone()))
        }
    };
    let empty = |d: &Option<String>| d.as_deref().is_none_or(str::is_empty);
    if empty(&description)
        && let Source::Pr { repo, number } = &source
        && let Some(info) = pr_info(repo, *number, &ctx.env)
        && !info.title.is_empty()
    {
        description = Some(strip_area(&info.title));
    }
    // A branch without a description is named by its branch (data-model.md "Patch").
    if empty(&description) {
        match &source {
            Source::Branch { name } => description = Some(name.clone()),
            Source::ForkBranch { branch, .. } => description = Some(branch.clone()),
            Source::Pr { .. } => {}
        }
    }
    let description = one_line(description.as_deref().unwrap_or(""));
    if description.is_empty() {
        return Err(Error::msg(format!(
            "{shown} needs a description (no PR title to take it from): debaser add {shown} \"<description>\""
        )));
    }
    let added = format!(
        "added {shown}: {description}{}",
        pin.as_deref()
            .map(|p| format!(" (pinned at {})", &p[..p.len().min(7)]))
            .unwrap_or_default()
    );
    let patch = Patch {
        source,
        description,
        added: today(),
        substitution: None,
        pin,
        acceptance: None,
    };
    let key = source_key(&patch.source);
    let Some(at) = at else {
        save(ctx, &mut list, patch, None)?;
        ctx.list = Some(list);
        return Ok(Outcome::new(Exit::Ok, vec![added]));
    };
    save(ctx, &mut list, patch, Some(at))?;
    let marked = list
        .patches
        .iter()
        .position(|p| source_key(&p.source) == key)
        .unwrap_or(0);
    ctx.list = Some(list);
    let mut lines = vec![added, String::new()];
    lines.extend(ordered(ctx, &[marked], None)?);
    Ok(Outcome::new(Exit::Ok, lines))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_description_is_one_line() {
        assert_eq!(one_line("  fix:\n the\tjump  "), "fix: the jump");
        assert_eq!(one_line(" \n "), "");
    }

    #[test]
    fn the_advertised_head_is_read_from_ls_remote_symref() {
        assert_eq!(
            advertised_head("ref: refs/heads/trunk\tHEAD\n0123\tHEAD\n").as_deref(),
            Some("trunk")
        );
        assert_eq!(advertised_head("0123\tHEAD\n"), None);
    }
}
