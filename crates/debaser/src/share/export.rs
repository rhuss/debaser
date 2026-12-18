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
use crate::git::git::{GitOpts, git_with, is_ancestor};
use crate::git::remotes::{push_url, without_credentials};
use crate::plugins::sources::github::github_base;
use crate::plugins::sources::parse::display;
use crate::recipes::validate::{LayerKind, parse_recipe};
use crate::run::base::has_commit;
use crate::share::credentials::credential_line;
use crate::share::format::{SCHEMA_URL, SharedList, SharedPatch, SharedRecipe, SharedSource, SharedUpstream, VERSION};
use crate::share::local_paths::local_path_line;
use crate::share::urls::{ForkRef, fork_url, public_fork, upstream_url};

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

/// debaser's own files and directories beside the patch list (`core::paths`):
/// a recipe's prompt file is never one of them, nor one of their temporary
/// copies, so an imported prompt cannot replace the list, the recipe or the
/// trust record (spec 014, FR-020, FR-021).
const RESERVED: [&str; 12] = [
    "patches.json",
    "recipe.toml",
    "trust.json",
    "run.json",
    "lock",
    "timings.json",
    "manifest.json",
    "published.json",
    "fixes.json",
    "work",
    "reports",
    "builds",
];

/// Why `path` cannot be a recipe's prompt file in debaser's directory:
/// outside it, or one of debaser's own files; `None` when it can.
pub fn prompt_path_problem(path: &str) -> Option<&'static str> {
    if !safe_relative(path) {
        return Some("is outside debaser's directory");
    }
    let Some(first) = Path::new(path).components().find_map(|c| match c {
        Component::Normal(n) => Some(n.to_string_lossy().to_lowercase()),
        _ => None,
    }) else {
        return Some("names no file");
    };
    let own = RESERVED
        .iter()
        .any(|r| first == *r || first.starts_with(&format!("{r}.")));
    own.then_some("is one of debaser's own files")
}

/// Whether no part of `path` below `dir` (the file itself included) is a
/// symbolic link, so reading or writing it stays inside `dir`.
pub fn without_links(dir: &Path, path: &str) -> bool {
    let mut at = dir.to_path_buf();
    for c in Path::new(path).components() {
        let Component::Normal(part) = c else {
            continue;
        };
        at.push(part);
        if std::fs::symlink_metadata(&at).is_ok_and(|m| m.file_type().is_symlink()) {
            return false;
        }
    }
    true
}

/// The pushed copies of `branches` on the fork at its public `url`, by one
/// `ls-remote` as a receiver makes it: no credential helper, no prompt and
/// no SSH (FR-013); `None` when the fork cannot be read that way.
fn ls_remote(repo: &Path, url: &str, branches: &[&str]) -> Option<BTreeMap<String, String>> {
    let mut args: Vec<String> = [
        "-c",
        "credential.helper=",
        "-c",
        "protocol.ssh.allow=never",
        "ls-remote",
        "--end-of-options",
        url,
    ]
    .map(String::from)
    .to_vec();
    args.extend(branches.iter().map(|b| format!("refs/heads/{b}")));
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let anonymous = GitOpts {
        env: [("GIT_TERMINAL_PROMPT", "0"), ("GIT_ASKPASS", "")]
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .to_vec(),
        ..GitOpts::default()
    };
    let out = git_with(repo, &args, &anonymous);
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
        let Some(public) = public_fork(&url, &base) else {
            return Err(stop(vec![format!(
                "the fork URL {} is not public; own branches {} need an https or GitHub fork",
                without_credentials(&url),
                own.join(", ")
            )]));
        };
        // Checked at the URL the file names, as a receiver reads it: a
        // private fork its owner reaches through the push URL is refused.
        let public_url = fork_url(&public, &base);
        pushed = ls_remote(&ctx.repo, &public_url, &own).ok_or_else(|| {
            stop(vec![format!(
                "the fork {public_url} is not publicly readable; own branches {} need a public fork",
                own.join(", ")
            )])
        })?;
        fork = Some(public);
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
    let recipe = local_recipe(&ctx.dir, &mut warnings)?;
    let shared = SharedList {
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
    };
    // Never a file `import` refuses: the same checks it makes (FR-016).
    if let Err(problem) = shared.check() {
        return Err(stop(vec![format!(
            "the shared file would be refused on import: {problem}"
        )]));
    }
    Ok((shared, warnings))
}

/// Stops the export when the inlined `text` of `file` holds a credential
/// (FR-014), naming the line, never the credential.
fn no_credential(file: &str, text: &str) -> Result<()> {
    match credential_line(text) {
        Some(line) => Err(stop(vec![format!(
            "{file} line {line} looks like it holds a credential; remove it from the recipe first"
        )])),
        None => Ok(()),
    }
}

/// Warns when the inlined `text` of `file` names an absolute path on this
/// machine (FR-011): it travels as it is, which the receiver may need to change.
fn local_path_warning(file: &str, text: &str, warnings: &mut Vec<String>) {
    if let Some(line) = local_path_line(text) {
        warnings.push(format!(
            "{file} line {line} names a path on this machine; the receiver may need to change it"
        ));
    }
}

/// The local recipe override and the prompt files it references, inlined;
/// `None` without one. A prompt path outside debaser's directory stops the
/// export (SC-006); a local path in the recipe or a prompt adds a warning.
fn local_recipe(dir: &Path, warnings: &mut Vec<String>) -> Result<Option<SharedRecipe>> {
    let path = Paths::new(dir).local_recipe();
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(Error::msg(format!("{}: {e}", path.display()))),
    };
    no_credential("recipe.toml", &text)?;
    local_path_warning("recipe.toml", &text, warnings);
    let recipe = parse_recipe(&text, &path.display().to_string(), LayerKind::Local)?;
    let mut prompts = BTreeMap::new();
    for (_, over) in recipe.prompts.iter().flat_map(|p| p.iter()) {
        let Some(file) = over.file.as_deref() else {
            continue;
        };
        if let Some(problem) = prompt_path_problem(file) {
            return Err(stop(vec![format!("the recipe's prompt file {file} {problem}")]));
        }
        if !without_links(dir, file) {
            return Err(stop(vec![format!(
                "the recipe's prompt file {file} goes through a symbolic link; copy the prompt into debaser's directory"
            )]));
        }
        let full = dir.join(file);
        let body = std::fs::read_to_string(&full).map_err(|e| Error::msg(format!("{}: {e}", full.display())))?;
        no_credential(file, &body)?;
        local_path_warning(file, &body, warnings);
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
