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
use crate::core::paths::{Env, Paths, common_dir_of, relative, resolve, resolve_dir};
use crate::core::text::visible;
use crate::core::upgrade;
use crate::git::git::{GitOpts, branch_exists, first_line, git, git_with, rev_parse};
use crate::plugins::sources::github::github_base;
use crate::plugins::sources::parse::display;
use crate::recipes::trust::{load_trust, read_repo_recipe, runs_of};
use crate::recipes::validate::{LayerKind, parse_recipe};
use crate::run::base::has_commit;
use crate::share::export::{prompt_path_problem, without_links};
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
    /// `--dir`: debaser's directory, as for every other command.
    pub dir: Option<String>,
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
    pub upstream_branch: String,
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

/// Reads and checks the file (FR-016, FR-016a): the shared list and upstream's
/// `owner/repo`. The patch list it becomes passes the patch list's own
/// validation here, before anything changes, so an import never writes a list
/// the other commands refuse (FR-020).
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
    // `--branch` is checked against the target, with its own refusals.
    let as_list = patch_list(&list, &repo, "origin", &list.branch);
    let raw = serde_json::to_value(&as_list).map_err(|e| refuse(format!("{shown}: {e}")))?;
    patchlist::validate(&raw, shown).map_err(|e| refuse(e.to_string()))?;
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
/// debaser's directory and are none of debaser's own files, and the file holds
/// exactly the ones it references (R10).
fn check_recipe(shown: &str, list: &SharedList) -> Result<()> {
    let Some(recipe) = &list.recipe else {
        return Ok(());
    };
    let wanted =
        referenced(list).map_err(|e| refuse(format!("{shown}: recipe.text: {}", first_line(&e.to_string()))))?;
    let given: BTreeSet<String> = recipe.prompts.iter().flat_map(|p| p.keys().cloned()).collect();
    for path in wanted.iter().chain(&given) {
        if let Some(problem) = prompt_path_problem(path) {
            return Err(refuse(format!("{shown}: recipe.prompts: {path} {problem}")));
        }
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

/// An argument as the confirmation shows it: quoted with its escapes when it
/// is empty or holds spaces, quotes or control characters, so two different
/// argument lists never read the same.
fn shown_arg(arg: &str) -> String {
    let plain = !arg.is_empty()
        && !arg
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || matches!(c, '"' | '\'' | '\\'));
    if plain { arg.to_string() } else { format!("{arg:?}") }
}

/// Every command and agent prompt the file brings, one line each, with
/// control characters made visible (FR-021): recipe steps, prompt overrides
/// with their text (inline or from their file), and acceptance checks.
pub fn commands(list: &SharedList) -> Result<Vec<String>> {
    let mut out = Vec::new();
    if let Some(recipe) = &list.recipe {
        let file = parse_recipe(&recipe.text, "recipe.toml", LayerKind::Local)?;
        // The prompts follow with their text, not only their file names.
        out.extend(runs_of(&file));
        for (name, over) in file.prompts.iter().flat_map(|p| p.iter()) {
            let line = match (&over.text, &over.file) {
                (Some(text), _) => format!("agent prompt {}: {text}", name.as_str()),
                (None, Some(path)) => {
                    let text = recipe
                        .prompts
                        .as_ref()
                        .and_then(|p| p.get(path))
                        .map_or("", String::as_str);
                    format!("agent prompt {} from {path}: {text}", name.as_str())
                }
                (None, None) => continue,
            };
            out.push(visible(&line));
        }
    }
    for p in &list.patches {
        if let Some(a) = &p.acceptance {
            let run: Vec<String> = a.run.iter().map(|x| shown_arg(x)).collect();
            out.push(visible(&format!(
                "acceptance check of {}: {}",
                display(&p.source.to_source()),
                run.join(" ")
            )));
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
            Err(others) => Err(refuse(format!("the file is for {repo}; {}", clone_remotes(&others)))),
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

/// The remotes a clone's refusal compared, each with what it points at:
/// `this clone's remotes are origin (me/widget) and upstream (other/widget)`.
fn clone_remotes(others: &[(String, String)]) -> String {
    let named: Vec<String> = others
        .iter()
        .map(|(remote, repo)| format!("{remote} ({repo})"))
        .collect();
    match named.as_slice() {
        [] => "this clone has no remote".to_string(),
        [one] => format!("this clone's remote is {one}"),
        [rest @ .., last] => format!("this clone's remotes are {} and {last}", rest.join(", ")),
    }
}

/// debaser's directory when `--dir` or `DEBASER_DIR` chooses one, whatever
/// the clone.
fn chosen_dir(args: &ImportArgs) -> Option<PathBuf> {
    let chosen = args.dir.as_deref().is_some_and(|d| !d.is_empty())
        || args.env.get("DEBASER_DIR").is_some_and(|d| !d.is_empty());
    chosen
        .then(|| resolve_dir(args.dir.as_deref(), &args.env, &args.cwd, Some(&args.cwd)).ok())
        .flatten()
}

/// A path as a shell reads it: quoted when it holds anything but plain characters.
fn shell_word(path: &str) -> String {
    let plain = !path.is_empty()
        && path
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '.' | '_' | '-' | '+' | ',' | ':' | '@'));
    if plain {
        path.to_string()
    } else {
        format!("'{}'", path.replace('\'', "'\\''"))
    }
}

/// debaser's directory for the clone at `top`: `--dir`, `DEBASER_DIR` or the
/// clone's own, as every other command resolves it.
fn debaser_dir(args: &ImportArgs, top: &Path) -> Result<PathBuf> {
    resolve_dir(args.dir.as_deref(), &args.env, &args.cwd, Some(&common_dir_of(top)?))
}

/// The refusals of an existing list, recipe override, prompt file or branch
/// in the clone at `top` (FR-019): nothing of the target is ever replaced.
fn refusals(top: &Path, dir: &Path, branch: &str, shared: &SharedList) -> Result<()> {
    state_refusals(dir, shared)?;
    branch_refusals(top, branch, shared)
}

/// The refusals of debaser's directory `dir`: state of another debaser, an
/// existing list, recipe override or prompt file.
fn state_refusals(dir: &Path, shared: &SharedList) -> Result<()> {
    upgrade::check(dir)?;
    let paths = Paths::new(dir);
    if paths.patch_list().exists() {
        return Err(refuse(format!("{} already holds a patch list", dir.display())));
    }
    if let Some(recipe) = &shared.recipe {
        if paths.local_recipe().exists() {
            return Err(refuse(format!(
                "{} already holds a local recipe override",
                paths.local_recipe().display()
            )));
        }
        for file in recipe.prompts.iter().flat_map(|p| p.keys()) {
            if !without_links(dir, file) || std::fs::symlink_metadata(dir.join(file)).is_ok() {
                return Err(refuse(format!("{} already exists", dir.join(file).display())));
            }
        }
    }
    Ok(())
}

/// The refusals of the integration branch in the clone at `top`.
fn branch_refusals(top: &Path, branch: &str, shared: &SharedList) -> Result<()> {
    if branch_exists(top, branch) {
        return Err(refuse(format!("branch {branch} already exists; pass --branch <other>")));
    }
    if branch == shared.upstream.branch {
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

/// Removes what `dir` holds, keeping `dir` itself.
fn empty_dir(dir: &Path) {
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        let _ = if entry.file_type().is_ok_and(|t| t.is_dir()) {
            std::fs::remove_dir_all(&path)
        } else {
            std::fs::remove_file(&path)
        };
    }
}

/// Clones `url` into `dir` with the network commands' safeguards: never
/// asking for credentials, stopped when the transfer stalls (no overall time
/// limit, so a large upstream can take its time).
fn clone(cwd: &Path, url: &str, dir: &str) -> crate::proc::ProcOutput {
    let env = [
        ("GIT_TERMINAL_PROMPT", "0"),
        ("GIT_HTTP_LOW_SPEED_LIMIT", "1000"),
        ("GIT_HTTP_LOW_SPEED_TIME", "60"),
    ]
    .into_iter()
    .filter(|(key, _)| std::env::var_os(key).is_none())
    .map(|(k, v)| (k.to_string(), v.to_string()))
    .collect();
    git_with(
        cwd,
        &["clone", "--quiet", "--end-of-options", url, dir],
        &GitOpts {
            env,
            ..GitOpts::default()
        },
    )
}

/// Imports the shared file (research R10).
pub fn import(args: &ImportArgs, asker: &dyn Asker) -> Result<Imported> {
    let (shared, repo) = read_file(args)?;
    let branch = args.branch.clone().unwrap_or_else(|| shared.branch.clone());
    let target = target(args, &repo)?;
    // Refusals that need no clone come before the question.
    match &target {
        Target::Adopt { top, .. } => refusals(top, &debaser_dir(args, top)?, &branch, &shared)?,
        Target::Clone(_) => {
            if let Some(dir) = chosen_dir(args) {
                state_refusals(&dir, &shared)?;
            }
        }
    }
    let lines = commands(&shared)?;
    if !lines.is_empty() && !args.yes && asker.ask(&Question::ImportCommands { lines })? != Answer::Yes {
        return Err(refuse("the commands were not imported; nothing was changed"));
    }
    let (top, remote, cloned) = match target {
        Target::Adopt { top, remote } => (top, remote, None),
        Target::Clone(dir) => {
            let url = format!("{}/{repo}.git", github_base(&args.env));
            let existed = dir.exists();
            // Checked again after the question: whatever appeared meanwhile is never touched.
            if std::fs::read_dir(&dir).is_ok_and(|mut d| d.next().is_some()) {
                return Err(refuse(format!("{} exists and is not empty", dir.display())));
            }
            let shown = dir.display().to_string();
            let out = clone(&args.cwd, &url, &shown);
            if !out.success() {
                // git removes what it created; a directory that existed is left alone.
                if !existed {
                    let _ = std::fs::remove_dir_all(&dir);
                }
                return Err(refuse(format!(
                    "cannot clone {url}: {}",
                    first_line(out.stderr_text().trim())
                )));
            }
            let top = std::fs::canonicalize(&dir).unwrap_or(dir);
            (top, "origin".to_string(), Some(existed))
        }
    };
    // A failed import leaves no clone it made: an `--into` directory that
    // existed (empty) stays, emptied again.
    let undo = |e: Error| {
        match cloned {
            Some(true) => empty_dir(&top),
            Some(false) => {
                let _ = std::fs::remove_dir_all(&top);
            }
            None => {}
        }
        e
    };
    let dir = debaser_dir(args, &top).map_err(undo)?;
    // Before the lock, which creates debaser's directory when it is missing.
    branch_refusals(&top, &branch, &shared).map_err(undo)?;
    // The lock while the list is written: an adopted clone or a `--dir`
    // others may use.
    let _held = lock::acquire(&dir, "import", &now_iso()).map_err(undo)?;
    refusals(&top, &dir, &branch, &shared).map_err(undo)?;
    let list = patch_list(&shared, &repo, &remote, &branch);
    write_list(&dir, &shared, &list).map_err(undo)?;
    let next = next_commands(args, &top, &dir, &list, &shared, cloned.is_some());
    Ok(Imported {
        directory: top,
        cloned: cloned.is_some(),
        repo,
        upstream_branch: shared.upstream.branch.clone(),
        patches: shared.patches.len(),
        pin: shared.upstream.pin.clone(),
        next,
    })
}

/// The ordinary patch list a shared file becomes (FR-020).
fn patch_list(shared: &SharedList, repo: &str, remote: &str, branch: &str) -> patchlist::PatchList {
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
    list
}

/// Writes the prompt files, the local recipe and then the patch list
/// (FR-020): the list last, so a target without it holds no import. On a
/// failure every file written here is removed again.
fn write_list(dir: &Path, shared: &SharedList, list: &patchlist::PatchList) -> Result<()> {
    let mut written: Vec<PathBuf> = Vec::new();
    let mut write = |path: PathBuf, text: &str| -> Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        write_atomic(&path, text.as_bytes())?;
        written.push(path);
        Ok(())
    };
    let mut result = Ok(());
    if let Some(recipe) = &shared.recipe {
        for (file, text) in recipe.prompts.iter().flatten() {
            // Checked again right before the write: no link leads out of `dir`.
            result = if without_links(dir, file) {
                write(dir.join(file), text)
            } else {
                Err(refuse(format!(
                    "{} goes through a symbolic link",
                    dir.join(file).display()
                )))
            };
            if result.is_err() {
                break;
            }
        }
        if result.is_ok() {
            result = write(Paths::new(dir).local_recipe(), &recipe.text);
        }
    }
    if result.is_ok() {
        result = patchlist::save(dir, list);
    }
    if result.is_err() {
        for path in written.iter().rev() {
            let _ = std::fs::remove_file(path);
        }
    }
    result
}

/// What to run next (FR-022): `cd` into a fresh clone, `list`, `trust` when
/// the clone holds a project recipe not trusted yet, then `build`.
fn next_commands(
    args: &ImportArgs,
    top: &Path,
    dir: &Path,
    list: &patchlist::PatchList,
    shared: &SharedList,
    cloned: bool,
) -> Vec<String> {
    let mut next = Vec::new();
    if cloned {
        let rel = relative(&args.cwd, top);
        next.push(format!(
            "cd {}",
            if rel.is_empty() { ".".into() } else { shell_word(&rel) }
        ));
    }
    // A chosen directory travels with the commands, absolute, so they find the list after the `cd`.
    let debaser = match chosen_dir(args) {
        Some(_) => format!("debaser --dir {}", shell_word(&dir.display().to_string())),
        None => "debaser".to_string(),
    };
    next.push(format!("{debaser} list"));
    // The project recipe a build would read: at the pinned commit when the
    // clone has it, else at the tracked upstream branch, else at HEAD.
    let tracked = format!("refs/remotes/{}/{}", list.upstream.remote, list.upstream.branch);
    let at = shared
        .upstream
        .pin
        .as_ref()
        .map(|p| p.commit.clone())
        .filter(|c| has_commit(top, c))
        .or_else(|| rev_parse(top, &tracked))
        .unwrap_or_else(|| "HEAD".into());
    if let Ok(Some(found)) = read_repo_recipe(top, &at) {
        let trusted = load_trust(dir)
            .trusted
            .get(&list.upstream.repo)
            .is_some_and(|t| t.sha256 == found.sha256);
        if !trusted {
            next.push(format!("{debaser} trust"));
        }
    }
    next.push(format!("{debaser} build"));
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
    fn a_refused_clone_names_every_remote_it_compared() {
        let pair = |remote: &str, repo: &str| (remote.to_string(), repo.to_string());
        assert_eq!(clone_remotes(&[]), "this clone has no remote");
        assert_eq!(
            clone_remotes(&[pair("origin", "me/widget")]),
            "this clone's remote is origin (me/widget)"
        );
        assert_eq!(
            clone_remotes(&[
                pair("mirror", "https://git.example.org/widget.git"),
                pair("origin", "me/widget"),
                pair("upstream", "other/widget"),
            ]),
            "this clone's remotes are mirror (https://git.example.org/widget.git), origin (me/widget) and upstream (other/widget)"
        );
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
                "agent prompt conflict from c.md: x",
                "acceptance check of acme/widget#1: {output} --version"
            ]
        );
        // An inline prompt alone still asks; escapes and odd arguments are shown as they are.
        let mut inline = shared(json!({ "text": "version = 2\n\n[prompts.check]\ntext = \"fix \\u001b[2Jit\"\n" }));
        inline.patches[0].acceptance.as_mut().unwrap().run = vec!["sh".into(), "-c".into(), "a b".into(), "".into()];
        assert_eq!(
            commands(&inline).unwrap(),
            [
                "agent prompt check: fix \\u001b[2Jit",
                "acceptance check of acme/widget#1: sh -c \"a b\" \"\""
            ]
        );
    }

    #[test]
    fn prompt_files_may_not_be_debasers_own_files() {
        for own in [
            "recipe.toml",
            "./patches.json",
            "Trust.json",
            "reports/x.md",
            "lock.tmp-1",
        ] {
            let text = format!("version = 2\n\n[prompts.conflict]\nfile = \"{own}\"\n");
            let bad = shared(json!({ "text": text, "prompts": { own: "x" } }));
            assert!(
                check_recipe("f.json", &bad)
                    .unwrap_err()
                    .to_string()
                    .ends_with("is one of debaser's own files"),
                "{own}"
            );
        }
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
            dir: None,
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
