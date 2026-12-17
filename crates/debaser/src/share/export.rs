//! `debaser export`'s work (spec 014, research R9; FR-009 to FR-015): the
//! patch list as a shared file. Own branches become branches of the public
//! fork, after checking that each has a pushed copy; the local recipe is
//! inlined with its prompt files. Nothing is fetched or written here.

use std::collections::BTreeMap;
use std::path::{Component, Path};

use crate::core::context::Context;
use crate::core::errors::{Error, Result};
use crate::core::patchlist::Source;
use crate::core::paths::Paths;
use crate::git::git::{git, is_ancestor};
use crate::git::remotes::{push_url, without_credentials};
use crate::plugins::sources::branch::pushed_copy;
use crate::plugins::sources::github::github_base;
use crate::plugins::sources::parse::display;
use crate::recipes::validate::{LayerKind, parse_recipe};
use crate::run::base::has_commit;
use crate::share::format::{SCHEMA_URL, SharedList, SharedPatch, SharedRecipe, SharedSource, SharedUpstream, VERSION};
use crate::share::urls::{ForkRef, public_fork, upstream_url};

/// A refusal of the export: `cannot export: <why>`, one line per reason.
fn stop(reasons: Vec<String>) -> Error {
    let mut lines: Vec<String> = reasons.into_iter().map(|r| format!("cannot export: {r}")).collect();
    let first = lines.remove(0);
    Error::explained(first, lines)
}

/// Whether `path` is relative and stays inside the directory it is read from.
pub fn safe_relative(path: &str) -> bool {
    let p = Path::new(path);
    !path.is_empty()
        && p.components()
            .all(|c| matches!(c, Component::Normal(_) | Component::CurDir))
}

/// The pushed copies of `branches` on the fork at `url`, by one `ls-remote`;
/// `None` when the fork cannot be read.
fn ls_remote(repo: &Path, url: &str, branches: &[&str]) -> Option<BTreeMap<String, String>> {
    let mut args = vec!["ls-remote".to_string(), "--end-of-options".into(), url.to_string()];
    args.extend(branches.iter().map(|b| format!("refs/heads/{b}")));
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let out = git(repo, &args);
    if !out.success() {
        return None;
    }
    Some(
        out.stdout_text()
            .lines()
            .filter_map(|l| {
                let (commit, name) = l.split_once('\t')?;
                Some((name.strip_prefix("refs/heads/")?.to_string(), commit.to_string()))
            })
            .collect(),
    )
}

/// The shared file of the context's patch list and the warnings for the user.
pub fn export(ctx: &Context) -> Result<(SharedList, Vec<String>)> {
    let list = ctx.list_of()?;
    let snap = ctx.snapshot()?;
    let base = github_base(&ctx.env);
    let mut warnings = Vec::new();
    let own: Vec<&str> = list
        .patches
        .iter()
        .filter_map(|p| match &p.source {
            Source::Branch { name } => Some(name.as_str()),
            _ => None,
        })
        .collect();
    // Own branches: where they were pushed, and whether a receiver can fetch it (FR-012, FR-013, FR-015).
    let mut fork: Option<ForkRef> = None;
    let mut pushed: BTreeMap<String, String> = BTreeMap::new();
    if !own.is_empty() {
        let Some(url) = snap.has_remote("origin").then(|| push_url(snap, "origin")).flatten() else {
            return Err(stop(vec![format!(
                "own branches {} need a fork to share them from; there is no origin remote",
                own.join(", ")
            )]));
        };
        fork = public_fork(&url, &base);
        if fork.is_none() {
            return Err(stop(vec![format!(
                "the fork URL {} is not public; own branches {} need an https or GitHub fork",
                without_credentials(&url),
                own.join(", ")
            )]));
        }
        pushed = match ls_remote(&ctx.repo, &url, &own) {
            Some(found) => found,
            None => {
                warnings.push("cannot reach the fork; checking the copies it had at the last fetch".into());
                own.iter()
                    .filter_map(|b| pushed_copy(snap, b).map(|c| (b.to_string(), c)))
                    .collect()
            }
        };
        let missing: Vec<String> = own
            .iter()
            .filter(|b| !pushed.contains_key(**b))
            .map(|b| format!("{b} has no pushed copy on the fork; push it first: debaser push {b}"))
            .collect();
        if !missing.is_empty() {
            return Err(stop(missing));
        }
    }
    let mut patches = Vec::new();
    let mut stops = Vec::new();
    for p in &list.patches {
        let source = match &p.source {
            Source::Branch { name } => {
                let at = &pushed[name];
                let local = snap.commit(&format!("refs/heads/{name}"));
                let here = has_commit(&ctx.repo, at);
                if !here {
                    warnings.push(format!(
                        "the receiver gets the pushed state of {name} (its pushed copy is not in this clone)"
                    ));
                } else if let Some(local) = local.filter(|l| l != at) {
                    if is_ancestor(&ctx.repo, at, &local) {
                        warnings.push(format!(
                            "the receiver gets the pushed state of {name} (local is ahead of its pushed copy)"
                        ));
                    } else if !is_ancestor(&ctx.repo, &local, at) {
                        warnings.push(format!(
                            "the receiver gets the pushed state of {name} (local has diverged from its pushed copy)"
                        ));
                    }
                }
                if let Some(pin) = &p.pin {
                    if !here {
                        stops.push(format!(
                            "{name}'s pin {} cannot be checked: its pushed copy is not in this clone; fetch it first: git fetch origin {name}",
                            &pin[..7]
                        ));
                    } else if !is_ancestor(&ctx.repo, pin, at) {
                        stops.push(format!("{name}'s pin {} is not on its pushed copy", &pin[..7]));
                    }
                }
                match fork.clone() {
                    Some(ForkRef::Repo(repo)) => SharedSource::ForkBranch {
                        repo: Some(repo),
                        url: None,
                        branch: name.clone(),
                    },
                    Some(ForkRef::Url(url)) => SharedSource::ForkBranch {
                        repo: None,
                        url: Some(url),
                        branch: name.clone(),
                    },
                    None => unreachable!("own branches have a public fork"),
                }
            }
            Source::ForkBranch {
                url: Some(url), branch, ..
            } => match public_fork(url, &base) {
                Some(ForkRef::Repo(repo)) => SharedSource::ForkBranch {
                    repo: Some(repo),
                    url: None,
                    branch: branch.clone(),
                },
                Some(ForkRef::Url(url)) => SharedSource::ForkBranch {
                    repo: None,
                    url: Some(url),
                    branch: branch.clone(),
                },
                None => {
                    stops.push(format!(
                        "{} fetches from {}, which a receiver cannot reach; use an https or GitHub URL",
                        display(&p.source),
                        without_credentials(url)
                    ));
                    continue;
                }
            },
            other => SharedSource::of(other).expect("not an own branch"),
        };
        patches.push(SharedPatch {
            source,
            description: p.description.clone(),
            added: p.added.clone(),
            pin: p.pin.clone(),
            acceptance: p.acceptance.as_ref().map(Into::into),
        });
    }
    if !stops.is_empty() {
        return Err(stop(stops));
    }
    let recipe = local_recipe(&ctx.dir)?;
    Ok((
        SharedList {
            schema: SCHEMA_URL.to_string(),
            version: VERSION,
            upstream: SharedUpstream {
                url: upstream_url(&list.upstream.repo),
                branch: list.upstream.branch.clone(),
                pin: list.upstream.pin.clone(),
            },
            branch: list.branch.clone(),
            base_recipe: list.base_recipe.clone(),
            patches,
            recipe,
        },
        warnings,
    ))
}

/// The local recipe override and the prompt files it references, inlined;
/// `None` without one. A prompt path outside debaser's directory stops the
/// export (SC-006).
fn local_recipe(dir: &Path) -> Result<Option<SharedRecipe>> {
    let path = Paths::new(dir).local_recipe();
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(Error::msg(format!("{}: {e}", path.display()))),
    };
    let recipe = parse_recipe(&text, &path.display().to_string(), LayerKind::Local)?;
    let mut prompts = BTreeMap::new();
    for (_, over) in recipe.prompts.iter().flat_map(|p| p.iter()) {
        let Some(file) = over.file.as_deref() else {
            continue;
        };
        if !safe_relative(file) {
            return Err(stop(vec![format!(
                "the recipe's prompt file {file} is outside debaser's directory"
            )]));
        }
        let full = dir.join(file);
        let body = std::fs::read_to_string(&full).map_err(|e| Error::msg(format!("{}: {e}", full.display())))?;
        prompts.insert(file.to_string(), body);
    }
    Ok(Some(SharedRecipe {
        text,
        prompts: (!prompts.is_empty()).then_some(prompts),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prompt_paths_must_stay_inside_the_directory() {
        for ok in ["prompts/conflict.md", "check.md", "./a/b.md"] {
            assert!(safe_relative(ok), "{ok}");
        }
        for bad in ["/etc/passwd", "../x.md", "a/../../x.md", ""] {
            assert!(!safe_relative(bad), "{bad}");
        }
    }

    #[test]
    fn a_stop_names_every_reason_on_its_own_line() {
        let e = stop(vec!["a has no pushed copy".into(), "b has no pushed copy".into()]);
        assert_eq!(e.to_string(), "cannot export: a has no pushed copy");
        assert_eq!(e.lines(), ["cannot export: b has no pushed copy"]);
    }
}
