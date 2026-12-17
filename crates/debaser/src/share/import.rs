//! `debaser import`'s work (spec 014, research R10; FR-016 to FR-023):
//! validates a shared file, adopts the clone it runs in or clones upstream,
//! confirms the commands the file brings, and writes an ordinary patch list
//! with the local recipe. It never builds, fetches patches or calls `gh`.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use crate::ask::{Answer, Asker, Question};
use crate::core::clock::now_iso;
use crate::core::errors::{Error, Result};
use crate::core::json::write_atomic;
use crate::core::lock;
use crate::core::patchlist::{self, Upstream, UpstreamPin};
use crate::core::paths::{Env, Paths, common_dir_of, relative, resolve};
use crate::git::git::{branch_exists, first_line, git};
use crate::plugins::sources::github::github_base;
use crate::plugins::sources::parse::display;
use crate::recipes::trust::{commands_of, load_trust, read_repo_recipe};
use crate::recipes::validate::{LayerKind, parse_recipe};
use crate::run::base::has_commit;
use crate::share::export::safe_relative;
use crate::share::format::{Problem, SharedList, parse};
use crate::share::urls::{github_repo_of, remote_for};

/// What `import` was asked to do.
#[derive(Debug, Clone)]
pub struct ImportArgs {
    /// The shared file, as given.
    pub file: String,
    /// `--into <dir>`: where to clone, outside a clone.
    pub into: Option<String>,
    /// `--branch <name>`: the integration branch instead of the file's.
    pub branch: Option<String>,
    /// `--yes`: import the file's commands without asking.
    pub yes: bool,
    pub cwd: PathBuf,
    pub env: Env,
}

/// What `import` did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Imported {
    /// The clone holding the new patch list.
    pub directory: PathBuf,
    /// The clone was made by this import.
    pub cloned: bool,
    /// `owner/repo` of upstream.
    pub repo: String,
    /// The upstream branch.
    pub branch: String,
    pub patches: usize,
    pub pin: Option<UpstreamPin>,
    /// The commands to run next.
    pub next: Vec<String>,
}

/// A refusal: `cannot import: <why>`.
fn refuse(why: impl Into<String>) -> Error {
    Error::msg(format!("cannot import: {}", why.into()))
}

/// Where the patch list goes.
enum Target {
    /// The clone `import` runs in, upstream fetched by `remote`.
    Adopt { top: PathBuf, remote: String },
    /// A fresh clone at this directory.
    Clone(PathBuf),
}

/// Reads and checks the file (FR-016, FR-016a): the shared list and upstream's `owner/repo`.
pub fn read_file(args: &ImportArgs) -> Result<(SharedList, String)> {
    let shown = &args.file;
    let path = resolve(&args.cwd, Path::new(shown));
    let text = std::fs::read_to_string(&path).map_err(|e| refuse(format!("{shown}: {e}")))?;
    let list = parse(&text).map_err(|p| match p {
        Problem::Version(v) => refuse(format!("{shown} has version {v}; this debaser reads version 1")),
        Problem::Malformed(m) => refuse(format!("{shown}: {m}")),
    })?;
    let Some(repo) = github_repo_of(&list.upstream.url, "https://github.com") else {
        return Err(refuse(format!(
            "{shown}: upstream.url: {} is not a GitHub repository",
            list.upstream.url
        )));
    };
    check_recipe(shown, &list)?;
    Ok((list, repo))
}

/// The prompt files the inlined recipe references.
fn referenced(list: &SharedList) -> Result<BTreeSet<String>> {
    let Some(recipe) = &list.recipe else {
        return Ok(BTreeSet::new());
    };
    let file = parse_recipe(&recipe.text, "recipe.toml", LayerKind::Local)?;
    Ok(file
        .prompts
        .iter()
        .flat_map(|p| p.iter())
        .filter_map(|(_, over)| over.file.clone())
        .collect())
}

/// The inlined recipe parses as a local recipe, its prompt files stay inside
/// debaser's directory, and the file holds exactly the ones it references (R10).
fn check_recipe(shown: &str, list: &SharedList) -> Result<()> {
    let Some(recipe) = &list.recipe else {
        return Ok(());
    };
    let wanted =
        referenced(list).map_err(|e| refuse(format!("{shown}: recipe.text: {}", first_line(&e.to_string()))))?;
    let given: BTreeSet<String> = recipe.prompts.iter().flat_map(|p| p.keys().cloned()).collect();
    if let Some(bad) = wanted.iter().chain(&given).find(|p| !safe_relative(p)) {
        return Err(refuse(format!(
            "{shown}: recipe.prompts: {bad} is outside debaser's directory"
        )));
    }
    if wanted != given {
        let names: Vec<&str> = wanted.iter().map(String::as_str).collect();
        return Err(refuse(format!(
            "{shown}: recipe.prompts: must hold exactly the prompt files the recipe references ({})",
            if names.is_empty() {
                "none".into()
            } else {
                names.join(", ")
            }
        )));
    }
    Ok(())
}

/// Every command and agent prompt the file brings, one line each (FR-021).
pub fn commands(list: &SharedList) -> Result<Vec<String>> {
    let mut out = Vec::new();
    if let Some(recipe) = &list.recipe {
        let file = parse_recipe(&recipe.text, "recipe.toml", LayerKind::Local)?;
        out.extend(commands_of(&file, ""));
    }
    for p in &list.patches {
        if let Some(a) = &p.acceptance {
            out.push(format!(
                "acceptance check of {}: {}",
                display(&p.source.to_source()),
                a.run.join(" ")
            ));
        }
    }
    Ok(out)
}

/// Decides where the list goes (FR-017, FR-018), changing nothing.
fn target(args: &ImportArgs, repo: &str) -> Result<Target> {
    let top = git(&args.cwd, &["rev-parse", "--show-toplevel"]);
    if top.success() {
        if args.into.is_some() {
            return Err(refuse("--into only applies outside a clone"));
        }
        let top = PathBuf::from(top.stdout_text().trim());
        return match remote_for(&top, repo, &github_base(&args.env)) {
            Ok(remote) => Ok(Target::Adopt { top, remote }),
            Err(others) => Err(refuse(format!(
                "this clone is of {}, the file is for {repo}",
                others.first().map_or("no GitHub repository", String::as_str)
            ))),
        };
    }
    let name = args
        .into
        .clone()
        .unwrap_or_else(|| repo.rsplit('/').next().unwrap_or(repo).to_string());
    let dir = resolve(&args.cwd, Path::new(&name));
    if std::fs::read_dir(&dir).is_ok_and(|mut d| d.next().is_some()) {
        return Err(refuse(format!("{name} exists and is not empty")));
    }
    Ok(Target::Clone(dir))
}

/// The refusals of an existing list or branch in the clone at `top` (FR-019).
fn refusals(top: &Path, dir: &Path, branch: &str, upstream_branch: &str) -> Result<()> {
    if Paths::new(dir).patch_list().exists() {
        return Err(refuse(format!("{} already holds a patch list", top.display())));
    }
    if branch_exists(top, branch) {
        return Err(refuse(format!("branch {branch} already exists; pass --branch <other>")));
    }
    if branch == upstream_branch {
        return Err(refuse(format!(
            "branch {branch} is the upstream branch; pass --branch <other>"
        )));
    }
    if !git(top, &["check-ref-format", "--branch", branch]).success() {
        return Err(refuse(format!(
            "{branch} is not a valid branch name; pass --branch <other>"
        )));
    }
    Ok(())
}

/// Imports the shared file (research R10).
pub fn import(args: &ImportArgs, asker: &dyn Asker) -> Result<Imported> {
    let (shared, repo) = read_file(args)?;
    let branch = args.branch.clone().unwrap_or_else(|| shared.branch.clone());
    let target = target(args, &repo)?;
    // Refusals that need no clone come before the question.
    if let Target::Adopt { top, .. } = &target {
        let dir = common_dir_of(top)?.join("debaser");
        refusals(top, &dir, &branch, &shared.upstream.branch)?;
    }
    let lines = commands(&shared)?;
    if !lines.is_empty() && !args.yes && asker.ask(&Question::ImportCommands { lines })? != Answer::Yes {
        return Err(refuse("the commands were not imported; nothing was changed"));
    }
    let (top, remote, cloned) = match target {
        Target::Adopt { top, remote } => (top, remote, false),
        Target::Clone(dir) => {
            let url = format!("{}/{repo}.git", github_base(&args.env));
            let existed = dir.exists();
            let shown = dir.display().to_string();
            let out = git(&args.cwd, &["clone", "--quiet", "--end-of-options", &url, &shown]);
            if !out.success() {
                if !existed {
                    let _ = std::fs::remove_dir_all(&dir);
                }
                return Err(refuse(format!(
                    "cannot clone {url}: {}",
                    first_line(out.stderr_text().trim())
                )));
            }
            let top = std::fs::canonicalize(&dir).unwrap_or(dir);
            (top, "origin".to_string(), true)
        }
    };
    let dir = common_dir_of(&top)?.join("debaser");
    let undo = |e: Error| {
        if cloned {
            let _ = std::fs::remove_dir_all(&top);
        }
        e
    };
    // The lock while the list is written into a clone others may use.
    let _held = if cloned {
        None
    } else {
        Some(lock::acquire(&dir, "import", &now_iso())?)
    };
    refusals(&top, &dir, &branch, &shared.upstream.branch).map_err(undo)?;
    write_list(&dir, &shared, &repo, &remote, &branch).map_err(undo)?;
    let next = next_commands(args, &top, &dir, &repo, &shared, cloned);
    Ok(Imported {
        directory: top,
        cloned,
        repo,
        branch: shared.upstream.branch.clone(),
        patches: shared.patches.len(),
        pin: shared.upstream.pin.clone(),
        next,
    })
}

/// Writes the patch list, the local recipe and its prompt files (FR-020).
fn write_list(dir: &Path, shared: &SharedList, repo: &str, remote: &str, branch: &str) -> Result<()> {
    let mut list = patchlist::create(Upstream {
        repo: repo.to_string(),
        remote: remote.to_string(),
        branch: shared.upstream.branch.clone(),
        pin: shared.upstream.pin.clone(),
    });
    list.branch = branch.to_string();
    list.base_recipe = shared.base_recipe.clone();
    list.rebase = None;
    list.patches = shared.patches.iter().map(|p| p.to_patch()).collect();
    patchlist::save(dir, &list)?;
    if let Some(recipe) = &shared.recipe {
        write_atomic(&Paths::new(dir).local_recipe(), recipe.text.as_bytes())?;
        for (file, text) in recipe.prompts.iter().flatten() {
            let path = dir.join(file);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            write_atomic(&path, text.as_bytes())?;
        }
    }
    Ok(())
}

/// What to run next (FR-022): `cd` into a fresh clone, `list`, `trust` when
/// the clone holds a project recipe not trusted yet, then `build`.
fn next_commands(
    args: &ImportArgs,
    top: &Path,
    dir: &Path,
    repo: &str,
    shared: &SharedList,
    cloned: bool,
) -> Vec<String> {
    let mut next = Vec::new();
    if cloned {
        let rel = relative(&args.cwd, top);
        next.push(format!("cd {}", if rel.is_empty() { ".".into() } else { rel }));
    }
    next.push("debaser list".into());
    // The project recipe at the pinned commit when the clone has it, else at HEAD.
    let at = shared
        .upstream
        .pin
        .as_ref()
        .map(|p| p.commit.clone())
        .filter(|c| has_commit(top, c))
        .unwrap_or_else(|| "HEAD".into());
    if let Ok(Some(found)) = read_repo_recipe(top, &at) {
        let trusted = load_trust(dir)
            .trusted
            .get(repo)
            .is_some_and(|t| t.sha256 == found.sha256);
        if !trusted {
            next.push("debaser trust".into());
        }
    }
    next.push("debaser build".into());
    next
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn shared(recipe: Value) -> SharedList {
        let mut v = json!({
            "version": 1,
            "upstream": { "url": "https://github.com/acme/widget.git", "branch": "main" },
            "branch": "debaser",
            "patches": [{ "source": { "kind": "pr", "repo": "acme/widget", "number": 1 },
                          "description": "one", "added": "2026-11-02",
                          "acceptance": { "run": ["{output}", "--version"] } }]
        });
        if !recipe.is_null() {
            v["recipe"] = recipe;
        }
        parse(&v.to_string()).unwrap()
    }

    #[test]
    fn the_prompt_map_must_equal_the_recipes_references_inside_the_directory() {
        let text = "version = 2\n\n[prompts.conflict]\nfile = \"prompts/conflict.md\"\n";
        let ok = shared(json!({ "text": text, "prompts": { "prompts/conflict.md": "x" } }));
        assert!(check_recipe("f.json", &ok).is_ok());
        let missing = shared(json!({ "text": text }));
        assert_eq!(
            check_recipe("f.json", &missing).unwrap_err().to_string(),
            "cannot import: f.json: recipe.prompts: must hold exactly the prompt files the recipe references (prompts/conflict.md)"
        );
        let extra = shared(json!({ "text": "version = 2\n", "prompts": { "a.md": "x" } }));
        assert!(
            check_recipe("f.json", &extra)
                .unwrap_err()
                .to_string()
                .ends_with("references (none)")
        );
        let escaping = "version = 2\n\n[prompts.conflict]\nfile = \"../../hooks/post-checkout\"\n";
        let bad = shared(json!({ "text": escaping, "prompts": { "../../hooks/post-checkout": "x" } }));
        assert_eq!(
            check_recipe("f.json", &bad).unwrap_err().to_string(),
            "cannot import: f.json: recipe.prompts: ../../hooks/post-checkout is outside debaser's directory"
        );
        let broken = shared(json!({ "text": "version = 2\nsteps = 3\n" }));
        assert!(
            check_recipe("f.json", &broken)
                .unwrap_err()
                .to_string()
                .starts_with("cannot import: f.json: recipe.text: "),
        );
    }

    #[test]
    fn the_commands_list_recipe_commands_prompts_and_acceptance_checks() {
        let text =
            "version = 2\n\n[[steps]]\nname = \"build\"\nrun = [\"make\"]\n\n[prompts.conflict]\nfile = \"c.md\"\n";
        let list = shared(json!({ "text": text, "prompts": { "c.md": "x" } }));
        assert_eq!(
            commands(&list).unwrap(),
            [
                "build: make",
                "agent prompt from: c.md",
                "acceptance check of acme/widget#1: {output} --version"
            ]
        );
    }

    #[test]
    fn outside_a_clone_the_target_is_the_repository_name_or_into_and_must_be_empty() {
        let base = std::env::temp_dir().join(format!("debaser-import-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let args = |into: Option<&str>| ImportArgs {
            file: "f.json".into(),
            into: into.map(String::from),
            branch: None,
            yes: false,
            cwd: base.clone(),
            env: Env::new(),
        };
        match target(&args(None), "acme/widget").unwrap() {
            Target::Clone(dir) => assert_eq!(dir, base.join("widget")),
            Target::Adopt { .. } => panic!("not a clone"),
        }
        std::fs::create_dir_all(base.join("full")).unwrap();
        std::fs::write(base.join("full/x"), "x").unwrap();
        assert_eq!(
            target(&args(Some("full")), "acme/widget").err().unwrap().to_string(),
            "cannot import: full exists and is not empty"
        );
        std::fs::create_dir_all(base.join("empty")).unwrap();
        assert!(matches!(
            target(&args(Some("empty")), "acme/widget"),
            Ok(Target::Clone(_))
        ));
        let _ = std::fs::remove_dir_all(&base);
    }
}
