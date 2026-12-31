//! `debaser export`'s work (spec 014, research R9; FR-009 to FR-015): the
//! patch list as a shared file. Own branches become branches of the public
//! fork, after checking that each has a pushed copy; the local recipe is
//! inlined with its prompt files. Nothing is fetched or written here.

use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};

use crate::core::context::Context;
use crate::core::errors::{Error, Result};
use crate::core::patchlist::{Patch, Source};
use crate::core::paths::Paths;
use crate::core::text::visible;
use crate::git::git::{GitOpts, first_line, git_with, has_commit, is_ancestor};
use crate::git::remotes::{push_url, without_credentials};
use crate::plugins::sources::github::github_base;
use crate::plugins::sources::parse::display;
use crate::recipes::validate::{LayerKind, parse_recipe};
use crate::share::credentials::{credential_line, credential_query};
use crate::share::format::{SCHEMA_URL, SharedList, SharedPatch, SharedRecipe, SharedSource, SharedUpstream, VERSION};
use crate::share::local_paths::local_path_line;
use crate::share::urls::{ForkRef, fork_url, public_fork, shown_url, upstream_url};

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

/// The git config keys the probe inherits from this machine: the ones that
/// say how to reach the network at all (`http.proxy`, `http.sslCAInfo`,
/// `http.sslBackend`, per URL included), never the ones that say who is
/// asking (a credential helper, an `insteadOf` rewrite, an `extraHeader`
/// token all stay neutralized).
const EGRESS: &str = r"^http(\..+)?\.(proxy|sslCAInfo|sslBackend)$";

/// Whether `key` is one of the [`EGRESS`] keys, matched case-insensitively
/// as git itself matches them (it prints the section and name of a key
/// lowercased), so nothing travels under a key the allowlist never named.
fn egress_key(key: &str) -> bool {
    static RE: std::sync::OnceLock<regex_lite::Regex> = std::sync::OnceLock::new();
    RE.get_or_init(|| regex_lite::Regex::new(&format!("(?i){EGRESS}")).expect("the egress keys are a valid pattern"))
        .is_match(key)
}

/// The [`EGRESS`] keys of the effective git config in `cwd`, as `-c` pairs
/// read under the normal environment, in git's NUL-separated form: one
/// `key\nvalue` entry per NUL, so a multi-line value stays one entry
/// instead of spilling its continuation lines as entries of their own
/// ([`egress_pairs`] drops those). Nothing when the read fails, so the
/// probe then runs without them and the stop below names git's own error.
fn egress_config(cwd: &Path) -> Vec<String> {
    let out = git_with(cwd, &["config", "-z", "--get-regexp", EGRESS], &GitOpts::default());
    if !out.success() {
        return Vec::new();
    }
    egress_pairs(&out.stdout_text())
}

/// The `-c` pairs of the NUL-separated `entries` of [`egress_config`]: one
/// `key\nvalue` per NUL-terminated entry, dropped when the value holds a
/// newline, for it cannot travel as one pair, or when the key is not one
/// of the [`EGRESS`] keys, checked again because the entries are parsed,
/// not trusted.
fn egress_pairs(entries: &str) -> Vec<String> {
    entries
        .split('\0')
        .filter_map(|entry| entry.split_once('\n'))
        .filter(|&(_, v)| !v.contains('\n'))
        .filter(|&(k, _)| egress_key(k))
        .map(|(k, v)| format!("{k}={v}"))
        .collect()
}

/// A fresh, uniquely named, empty directory below `temp`, where the
/// anonymous probe runs: no repository can sit in a directory that did not
/// exist a moment ago and whose name only this process knows. The temporary
/// directory's error, as text, when it cannot hold one.
fn fresh_probe_dir(temp: &Path) -> std::result::Result<PathBuf, String> {
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let dir = temp.join(format!(
        "debaser-export-probe-{}-{nanos}-{}",
        std::process::id(),
        N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    std::fs::create_dir(&dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    Ok(dir)
}

/// The identity-bearing config keys the probe must never see: a URL
/// rewrite, an authentication header or cookie file for any URL, or a
/// credential helper. `git config --show-origin --get-regexp` of these,
/// run under the probe's anonymous environment, proves whether that
/// environment really kept every config file out.
const IDENTITY: &str = r"^(url\.|http(\..+)?\.(extraHeader|cookieFile)|credential\.)";

/// The config origin that breaks the probe's anonymity, if the listing
/// `entries` of [`IDENTITY`] keys holds one: `git config --show-origin
/// --get-regexp` prints one `<origin>\t<key> <value>` line per entry, and
/// an origin that is not the command line names a real source (a config
/// file above all, a blob or standard input just as well), which the
/// anonymous environment was to keep out. A line without an origin is the
/// continuation of the entry above it, which has been judged already.
fn foreign_origin(entries: &str) -> Option<String> {
    entries.lines().find_map(|l| {
        let (origin, _) = l.split_once('\t')?;
        (origin != "command line:").then(|| origin.to_string())
    })
}

/// How the anonymous probe failed: git's own error text of the
/// `ls-remote`, or why its anonymity could not be proven, which says
/// nothing about the fork and must stop the export on its own.
enum ProbeFailure {
    /// Git's error text of the `ls-remote`, made visible.
    Failed(String),
    /// The config origin the probe read despite the isolation, or the
    /// failure of the check that was to prove it read none.
    Unproven(String),
}

/// The pushed copies of `branches` on the fork at its public `url`, by one
/// `ls-remote` as a receiver makes it (FR-013); how the probe failed, when
/// the fork cannot be read that way.
///
/// The probe answers for a reader with no account and no credentials of this
/// machine, so it can inherit none: it reads none of the user's, the
/// system's or any repository's git configuration (`GIT_CONFIG_COUNT=0`,
/// `GIT_CONFIG_GLOBAL`/`GIT_CONFIG_SYSTEM` at nothing, `GIT_CONFIG_NOSYSTEM`
/// set for the git builds that read a fixed system file anyway, and
/// `GIT_CONFIG_PARAMETERS` empty), where an `http.<url>.extraHeader` with a
/// token would answer for a private fork, and it consults no credential
/// helper, prompts for nothing and refuses SSH. That isolation is proven,
/// not assumed: `git config --show-origin --get-regexp` of the
/// identity-bearing keys ([`IDENTITY`]), run once in the probe's directory
/// under the same anonymous environment, must list no entry from a real
/// config file ([`foreign_origin`]; the command line, which is the probe's
/// own, may answer), or the export stops rather than let a git build that
/// ignores the environment vouch for a private fork. No repository of this
/// machine reaches it either, through discovery or through the environment:
/// it runs in a fresh, uniquely named, empty directory below the system's
/// temporary directory, removed again once the probe has run, with
/// `GIT_CEILING_DIRECTORIES` at that temporary directory itself, a proper
/// ancestor of the probe's directory and so where a ceiling really stops
/// git's repository discovery, and the environment variables that would
/// name a repository (`GIT_DIR` above all, which no ceiling stops) are
/// cleared. How this machine reaches the network at all is the one thing it
/// does inherit, because without it a machine behind a corporate proxy or
/// a custom CA would read every fork as private: the [`EGRESS`] keys of the
/// effective config in `config_cwd`, read under the normal environment as
/// git's NUL-separated entries, travel in as `-c` pairs. Still inherited
/// from the environment, as the way this machine reaches the network too,
/// and naming no identity: the proxy and CA variables git reads there
/// (`http_proxy`, `GIT_SSL_CAINFO`).
fn ls_remote(
    config_cwd: &Path,
    url: &str,
    branches: &[&str],
) -> std::result::Result<BTreeMap<String, String>, ProbeFailure> {
    let mut args: Vec<String> = Vec::new();
    for pair in ["credential.helper=", "protocol.ssh.allow=never"] {
        args.push("-c".into());
        args.push(pair.into());
    }
    for pair in egress_config(config_cwd) {
        args.push("-c".into());
        args.push(pair);
    }
    args.extend(["ls-remote".into(), "--end-of-options".into(), url.to_string()]);
    args.extend(branches.iter().map(|b| format!("refs/heads/{b}")));
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let temp = std::env::temp_dir();
    let outside = fresh_probe_dir(&temp).map_err(ProbeFailure::Failed)?;
    let ceiling = temp.display().to_string();
    let anonymous = GitOpts {
        env: [
            ("GIT_TERMINAL_PROMPT", "0"),
            ("GIT_ASKPASS", ""),
            ("GIT_CONFIG_COUNT", "0"),
            ("GIT_CONFIG_PARAMETERS", ""),
            ("GIT_CONFIG_GLOBAL", "/dev/null"),
            ("GIT_CONFIG_SYSTEM", "/dev/null"),
            ("GIT_CONFIG_NOSYSTEM", "1"),
            ("GIT_CEILING_DIRECTORIES", ceiling.as_str()),
            // No repository named by the environment either: GIT_DIR, which
            // no ceiling stops, and its kin are cleared.
            ("GIT_DIR", ""),
            ("GIT_WORK_TREE", ""),
            ("GIT_COMMON_DIR", ""),
            ("GIT_INDEX_FILE", ""),
            ("GIT_OBJECT_DIRECTORY", ""),
            ("GIT_NAMESPACE", ""),
        ]
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .to_vec(),
        ..GitOpts::default()
    };
    // The isolation is proven, not assumed: what the anonymous environment
    // still reads of the identity-bearing config names its origin, and an
    // origin that is not the command line is a real config file, which the
    // probe must not have seen to answer for a reader. The empty listing
    // (exit 1) proves it saw none; a check that fails some other way proves
    // nothing either.
    let check = git_with(
        &outside,
        &["config", "--show-origin", "--get-regexp", IDENTITY],
        &anonymous,
    );
    let unproven = if check.success() {
        foreign_origin(&check.stdout_text()).map(|origin| format!("git read {}", visible(&origin)))
    } else if check.code == Some(1) {
        None
    } else {
        let text = if check.stderr.is_empty() {
            check.stdout_text()
        } else {
            check.stderr_text()
        };
        let text = first_line(text.trim());
        Some(format!(
            "the check of the probe's isolation failed: {}",
            visible(if text.is_empty() { "git config failed" } else { text })
        ))
    };
    if let Some(why) = unproven {
        let _ = std::fs::remove_dir(&outside);
        return Err(ProbeFailure::Unproven(why));
    }
    let out = git_with(&outside, &args, &anonymous);
    let _ = std::fs::remove_dir(&outside);
    if !out.success() {
        let text = if out.stderr.is_empty() {
            out.stdout_text()
        } else {
            out.stderr_text()
        };
        let text = first_line(text.trim());
        return Err(ProbeFailure::Failed(if text.is_empty() {
            "git ls-remote failed".into()
        } else {
            visible(text)
        }));
    }
    Ok(out
        .stdout_text()
        .lines()
        .filter_map(|l| {
            let (commit, name) = l.split_once('\t')?;
            Some((name.strip_prefix("refs/heads/")?.to_string(), commit.to_string()))
        })
        .collect())
}

/// Why an explicit fork branch fails its anonymous probe (FR-013): `None`
/// when a receiver can fetch it. `probed` holds each fork's heads, or its
/// probe's failure, from the one `ls-remote` that ran for every patch on it.
fn fork_branch_problem(
    probed: &BTreeMap<String, std::result::Result<BTreeMap<String, String>, String>>,
    fork: &ForkRef,
    base: &str,
    branch: &str,
) -> Option<String> {
    let url = fork_url(fork, base);
    match probed.get(&url)? {
        Err(why) => Some(format!("{url}, {why}")),
        Ok(heads) if !heads.contains_key(branch) => Some(format!("{url}, which holds no {branch} branch")),
        _ => None,
    }
}

/// The shared file of the context's patch list and the warnings for the user.
pub fn export(ctx: &Context) -> Result<(SharedList, Vec<String>)> {
    let list = ctx.list_of()?;
    let snap = ctx.snapshot()?;
    let base = github_base(&ctx.env);
    let mut warnings = Vec::new();
    // A substitute is shared as the own branch it is: the receiver gets the
    // commits this list builds, not the pull request they replace.
    let own: Vec<&str> = list.patches.iter().filter_map(Patch::own_branch).collect();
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
        // A credential in the fork URL's query string survives
        // `without_credentials`, which drops authority userinfo only, so it
        // would travel into the shared file and vouch for the probe's
        // anonymous read below (FR-014): the URL shows without it, never
        // with it.
        if credential_query(&url) {
            return Err(stop(vec![format!(
                "the fork URL {} carries a credential in its query string; drop it from the remote's URL and use a git credential helper",
                shown_url(&url)
            )]));
        }
        let moved: Vec<String> = list
            .patches
            .iter()
            .filter_map(|p| p.substitution.as_ref())
            .filter(|copy| copy.fork != without_credentials(&url))
            .map(|copy| format!("{}: origin no longer pushes to the recorded fork", copy.branch))
            .collect();
        if !moved.is_empty() {
            return Err(stop(moved));
        }
        let Some(public) = public_fork(&url, &base) else {
            return Err(stop(vec![format!(
                "the fork URL {} is not public; own branches {} need an https or GitHub fork",
                shown_url(&url),
                own.join(", ")
            )]));
        };
        // Checked at the URL the file names, as a receiver reads it: a
        // private fork its owner reaches through the push URL is refused.
        // The probe's own failure shows too, so a network or proxy problem
        // never poses as a private fork, and an anonymity that cannot be
        // proven stops the export on its own, naming what was read.
        let public_url = fork_url(&public, &base);
        pushed = ls_remote(&ctx.repo, &public_url, &own).map_err(|failed| match failed {
            ProbeFailure::Failed(text) => stop(vec![
                format!(
                    "the fork {public_url} is not publicly readable; own branches {} need a public fork",
                    own.join(", ")
                ),
                format!("the anonymous read of the fork failed: {text}"),
            ]),
            ProbeFailure::Unproven(why) => stop(vec![format!(
                "the anonymous read of the fork could not be proven: {why}"
            )]),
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
    // Explicit fork branches are checked the same way (FR-013): the file
    // names the fork a receiver fetches from, so a private or removed one
    // stops the export, and so does a branch that is no longer there. Each
    // fork is probed once, by one anonymous `ls-remote`, for every patch on
    // it; a fork whose URL carries a credential is refused below instead,
    // before any probe reads it.
    let mut wanted: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for p in &list.patches {
        match &p.source {
            Source::ForkBranch {
                url: Some(url), branch, ..
            } => {
                if !credential_query(url)
                    && let Some(fork) = public_fork(url, &base)
                {
                    wanted.entry(fork_url(&fork, &base)).or_default().push(branch.clone());
                }
            }
            Source::ForkBranch {
                repo: Some(repo),
                branch,
                ..
            } => {
                wanted
                    .entry(fork_url(&ForkRef::Repo(repo.clone()), &base))
                    .or_default()
                    .push(branch.clone());
            }
            _ => {}
        }
    }
    let mut probed: BTreeMap<String, std::result::Result<BTreeMap<String, String>, String>> = BTreeMap::new();
    for (url, branches) in &wanted {
        let refs: Vec<&str> = branches.iter().map(String::as_str).collect();
        let heads = ls_remote(&ctx.repo, url, &refs).map_err(|failed| match failed {
            ProbeFailure::Failed(text) => {
                format!("which a receiver cannot read: the anonymous read of the fork failed: {text}")
            }
            ProbeFailure::Unproven(why) => {
                format!("whose anonymous read could not be proven, so the export stops: {why}")
            }
        });
        probed.insert(url.clone(), heads);
    }

    let mut patches = Vec::new();
    let mut stops = Vec::new();
    for p in &list.patches {
        if let Some(copy) = &p.substitution {
            warnings.push(format!(
                "the receiver gets {} in place of {}, without the link to the PR",
                copy.branch,
                display(&p.source)
            ));
        }
        let source = match p.effective_source().as_ref() {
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
                // As a branch of the public fork (FR-012); without one the
                // export stopped above, and this keeps it refused rather
                // than panicked.
                match &fork {
                    Some(fork) => fork.branch_source(name),
                    None => {
                        stops.push(format!("{name} has no public fork to be shared from"));
                        continue;
                    }
                }
            }
            Source::ForkBranch {
                url: Some(url), branch, ..
            } => {
                if credential_query(url) {
                    // Named by its branch and its URL without the
                    // credential: the display of the source would show both.
                    stops.push(format!(
                        "the {branch} branch of {} carries a credential in its query string; drop it from the patch first",
                        shown_url(url)
                    ));
                    continue;
                }
                match public_fork(url, &base) {
                    Some(fork) => match fork_branch_problem(&probed, &fork, &base, branch) {
                        None => fork.branch_source(branch),
                        Some(why) => {
                            stops.push(format!("{} fetches from {why}", display(&p.source)));
                            continue;
                        }
                    },
                    None => {
                        stops.push(format!(
                            "{} fetches from {}, which a receiver cannot reach; use an https or GitHub URL",
                            display(&p.source),
                            shown_url(url)
                        ));
                        continue;
                    }
                }
            }
            Source::ForkBranch {
                repo: Some(repo),
                branch,
                ..
            } => {
                let fork = ForkRef::Repo(repo.clone());
                match fork_branch_problem(&probed, &fork, &base, branch) {
                    None => fork.branch_source(branch),
                    Some(why) => {
                        stops.push(format!("{} fetches from {why}", display(&p.source)));
                        continue;
                    }
                }
            }
            other => SharedSource::of(other).expect("not an own branch"),
        };
        // A patch's own text travels too (FR-014): a credential in its
        // description or acceptance check stops the export, naming the patch,
        // never the credential.
        if let Some(line) = credential_line(&p.description) {
            stops.push(format!(
                "{}'s description line {line} looks like it holds a credential; remove it from the patch first",
                display(&p.source)
            ));
        }
        if p.acceptance.as_ref().is_some_and(|a| {
            a.run.iter().any(|arg| credential_line(arg).is_some())
                || a.r#match.as_deref().is_some_and(|m| credential_line(m).is_some())
        }) {
            stops.push(format!(
                "{}'s acceptance check looks like it holds a credential; remove it from the patch first",
                display(&p.source)
            ));
        }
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

    /// What `git config -z --get-regexp` hands back: one `key\nvalue` per
    /// NUL-terminated entry, the trailing NUL included, the section and
    /// name lowercased as git prints them.
    #[test]
    fn egress_pairs_take_whole_single_line_entries_of_egress_keys_only() {
        let entries =
            "http.proxy\nhttp://proxy:3128\0http.sslcainfo\n/etc/ca.pem\0http.https://x.example.proxy\nhttp://p:1\0";
        assert_eq!(
            egress_pairs(entries),
            vec![
                "http.proxy=http://proxy:3128",
                "http.sslcainfo=/etc/ca.pem",
                "http.https://x.example.proxy=http://p:1",
            ]
        );
        // A multi-line value stays one entry and is dropped whole: its
        // continuation line, shaped like a URL rewrite, never becomes a
        // `-c` pair of its own.
        assert_eq!(
            egress_pairs("http.proxy\nline1\nurl.https://readable.git.insteadOf git@private:hidden.git\0"),
            Vec::<String>::new()
        );
        // An entry whose key the egress allowlist never named never
        // travels, however it got into the listing.
        assert_eq!(egress_pairs("credential.helper\n!f()\0"), Vec::<String>::new());
        assert_eq!(
            egress_pairs("url.https://readable.git.insteadOf\ngit@private:hidden.git\0"),
            Vec::<String>::new()
        );
        assert_eq!(egress_pairs(""), Vec::<String>::new());
    }

    /// What `git config --show-origin --get-regexp` prints under the
    /// anonymous environment: one `<origin>\t<key> <value>` line per entry.
    #[test]
    fn an_origin_that_is_not_the_command_line_breaks_the_anonymity() {
        let file =
            "file:/Library/Developer/CommandLineTools/usr/share/git-core/gitconfig\tcredential.helper osxkeychain\n";
        assert_eq!(
            foreign_origin(&format!("{file}command line:\tcredential.helper \n")).as_deref(),
            Some("file:/Library/Developer/CommandLineTools/usr/share/git-core/gitconfig")
        );
        // Only the command line, the probe's own `-c` pairs: the isolation
        // held, the read stays anonymous.
        assert_eq!(foreign_origin("command line:\tcredential.helper \n"), None);
        assert_eq!(foreign_origin(""), None);
        // Any other origin is a real source too, and a continuation line of
        // a multi-line value, which names no origin, decides nothing.
        assert_eq!(
            foreign_origin("blob:abcd\turl.x.insteadof y").as_deref(),
            Some("blob:abcd")
        );
        assert_eq!(
            foreign_origin("file:/etc/gitconfig\tcredential.helper one\ntwo\n").as_deref(),
            Some("file:/etc/gitconfig")
        );
    }
}
