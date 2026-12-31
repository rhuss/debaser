//! The helpers of the ported integration tests: the API of
//! `tests/support/world.ts` on top of the Rust test world. Unlike the
//! TypeScript suite, which called `main()` in-process, every command runs the
//! debaser binary (`CARGO_BIN_EXE_debaser`) as a child process, with the
//! clock hook set (`DEBASER_TEST_CLOCK`, moved on a minute per run).
//!
//! The helpers panic on any setup failure: a broken world is a broken test.
//! Writing debaser's v2 state files directly (the patch list in `configure`,
//! a run state through `debaser::core::runstate`) is allowed here, unlike in
//! parity scenarios, because only the Rust binary reads them.
#![allow(dead_code, unused_imports)]

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use serde_json::{Map, Value, json};

pub use crate::support::world::{
    ArtifactSpec, DependenciesSpec, Format, GhAnswer, GhMode, Invocation, PromptSpec, Status, StubRecipe, StubStep,
    UPSTREAM_REPO, World, harness_script,
};

/// Files to write or commit: `(path, text)` pairs.
pub type Files<'a> = &'a [(&'a str, &'a str)];

fn files(f: Files) -> BTreeMap<String, String> {
    f.iter().map(|(p, t)| (p.to_string(), t.to_string())).collect()
}

/// A fresh test world for the Rust binary.
pub fn world() -> World {
    World::new(Format::V2).expect("the test world")
}

/// `git <args>` in `cwd` with the world's environment; its trimmed stdout.
/// Panics when git fails.
pub fn git(w: &World, cwd: &Path, args: &[&str]) -> String {
    w.git(cwd, args).unwrap_or_else(|e| panic!("{e}"))
}

/// `git <args>` in `cwd`, or `None` when git fails.
pub fn try_git(w: &World, cwd: &Path, args: &[&str]) -> Option<String> {
    w.git(cwd, args).ok()
}

/// Writes `files` below `cwd`, creating directories.
pub fn write(cwd: &Path, f: Files) {
    for (path, text) in f {
        let full = cwd.join(path);
        if let Some(parent) = full.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(&full, text).unwrap_or_else(|e| panic!("{}: {e}", full.display()));
    }
}

/// Commits `files` in `cwd`; the commit id.
pub fn commit(w: &World, cwd: &Path, f: Files, message: &str) -> String {
    w.commit(cwd, &files(f), message).unwrap_or_else(|e| panic!("{e}"))
}

/// The text of `path`.
pub fn read(path: impl AsRef<Path>) -> String {
    let path = path.as_ref();
    fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn change(f: Files) -> crate::support::world::Change {
    crate::support::world::Change {
        files: files(f),
        ..Default::default()
    }
}

/// A branch in the clone off upstream main with `files` committed.
pub fn branch(w: &mut World, name: &str, f: Files) -> String {
    branch_from(w, name, f, "upstream/main")
}

/// A branch in the clone off `from` with `files` committed.
pub fn branch_from(w: &mut World, name: &str, f: Files, from: &str) -> String {
    w.own_branch(name, from, &change(f)).unwrap_or_else(|e| panic!("{e}"))
}

/// A commit published as `refs/pull/<n>/head` on `<github>/<repo>.git`.
pub fn pull_request(w: &mut World, repo: &str, n: u32, f: Files) -> String {
    w.pull_request(repo, n, &change(f)).unwrap_or_else(|e| panic!("{e}"))
}

/// A branch published on `<github>/<repo>.git`.
pub fn fork_branch(w: &mut World, repo: &str, name: &str, f: Files) -> String {
    w.fork_branch(repo, name, &change(f)).unwrap_or_else(|e| panic!("{e}"))
}

/// A commit on upstream's main.
pub fn upstream_moves(w: &mut World, f: Files) -> String {
    w.upstream_moves(&change(f)).unwrap_or_else(|e| panic!("{e}"))
}

/// An annotated tag `name` on upstream's `commit`, pushed to upstream.
pub fn tag(w: &World, name: &str, commit: &str) {
    w.tag(name, commit).unwrap_or_else(|e| panic!("{e}"));
}

/// Moves upstream's tag `name` to `commit`.
pub fn move_tag(w: &World, name: &str, commit: &str) {
    w.move_tag(name, commit).unwrap_or_else(|e| panic!("{e}"));
}

/// An own PR: `name` pushed to the fork and published as upstream's
/// `refs/pull/<n>/head`; no local branch.
pub fn own_pull_request(w: &mut World, n: u32, name: &str, f: Files) -> String {
    w.own_pull_request(n, name, &change(f))
        .unwrap_or_else(|e| panic!("{e}"))
}

/// An answer of the fake `gh`.
pub fn gh(state: &str, title: &str) -> GhAnswer {
    GhAnswer {
        state: state.into(),
        title: title.into(),
        body: None,
        merge_commit: None,
        head: None,
    }
}

/// A `gh` that answers `gh pr view <n> --repo <repo>` from `answers`
/// (keyed `owner/repo#n`).
pub fn stub_gh(w: &mut World, answers: Vec<(&str, GhAnswer)>) {
    let map = answers.into_iter().map(|(k, a)| (k.to_string(), a)).collect();
    w.apply(&crate::support::world::Action::StubGh(map))
        .unwrap_or_else(|e| panic!("{e}"));
}

/// A `gh` that always fails, so PR state comes from ancestry.
pub fn no_gh(w: &mut World) {
    w.set_gh(GhMode::None).unwrap();
}

/// A `gh` that is not logged in: unavailable for the rest of the run.
pub fn gh_not_logged_in(w: &mut World) {
    w.set_gh(GhMode::NotLoggedIn).unwrap();
}

/// No `gh` at all on the run's `PATH`.
pub fn gh_missing(w: &mut World) {
    w.set_gh(GhMode::Missing).unwrap();
}

/// A `gh` that answers the first lookup like the stub, then is not logged in
/// for the rest of the run.
pub fn gh_gone_after_first(w: &mut World) {
    w.set_gh(GhMode::GoneAfterFirst).unwrap();
}

/// The PR lookups the stub `gh` logged (`repo#number` each), and clears the log.
pub fn gh_calls(w: &World) -> Vec<String> {
    w.gh_calls().unwrap_or_else(|e| panic!("{e}"))
}

/// The debaser directory.
pub fn dir_of(w: &World) -> PathBuf {
    w.dir()
}

/// The installed artifact of a world built in place (`configure`'s default).
pub fn install_path(w: &World) -> PathBuf {
    w.clone.join("dist/widget-custom")
}

/// A world's default build directory, beside the clone.
pub fn tree_of(w: &World) -> PathBuf {
    w.root.join("clone-debaser")
}

/// The installed artifact of a world built in its build directory (`configure_tree`).
pub fn tree_install_path(w: &World) -> PathBuf {
    tree_of(w).join("dist/widget-custom")
}

/// The stub recipe: typecheck fails while a `.txt` file says BROKEN, build
/// writes the first-parent merges (parents, then subject) to the artifact.
pub fn stub_recipe() -> StubRecipe {
    StubRecipe::default()
}

/// The stub steps with step `name` running `run` instead.
pub fn with_step(name: &str, run: &[&str]) -> StubRecipe {
    let mut r = StubRecipe::default();
    let step = r
        .steps
        .iter_mut()
        .find(|s| s.name == name)
        .unwrap_or_else(|| panic!("no stub step {name}"));
    step.run = run.iter().map(|s| s.to_string()).collect();
    r
}

/// A recipe step.
pub fn step(name: &str, run: &[&str]) -> StubStep {
    StubStep {
        name: name.into(),
        run: run.iter().map(|s| s.to_string()).collect(),
        parser: None,
        timeout: None,
        before: None,
        after: None,
    }
}

/// The local recipe a test runs with: the stub recipe in v2, with `raw`
/// (top-level keys, v2 names) right after `replace_steps`.
pub fn recipe_text(recipe: &StubRecipe, raw: &str) -> String {
    let text = recipe.render(Format::V2);
    if raw.is_empty() {
        text
    } else {
        text.replacen("replace_steps = true\n", &format!("replace_steps = true\n{raw}\n"), 1)
    }
}

/// What `configure` writes besides the patches.
pub struct Extra {
    /// Top-level patch list keys (v2 names) set over the defaults; `null`
    /// removes a key.
    pub list: Value,
    /// Keys set on the patch named by its `add` argument.
    pub patch: Vec<(String, Value)>,
    /// The local recipe; `None` writes none.
    pub recipe: Option<StubRecipe>,
    /// Top-level recipe keys (v2) written into the local recipe.
    pub raw: String,
}

impl Default for Extra {
    fn default() -> Self {
        Extra {
            list: json!({}),
            patch: Vec::new(),
            recipe: Some(StubRecipe::default()),
            raw: String::new(),
        }
    }
}

impl Extra {
    /// Top-level patch list keys set over the defaults.
    pub fn list(list: Value) -> Extra {
        Extra {
            list,
            ..Default::default()
        }
    }

    /// The default patch list with `recipe` as the local recipe.
    pub fn recipe(recipe: StubRecipe) -> Extra {
        Extra {
            recipe: Some(recipe),
            ..Default::default()
        }
    }

    /// Sets `key` on the patch added as `arg`.
    pub fn patch(mut self, arg: &str, keys: Value) -> Extra {
        self.patch.push((arg.to_string(), keys));
        self
    }
}

/// Writes `patches.json` with `patches` (in order, each described as
/// `about <arg>`, added 2026-11-04) and the local recipe. Like the TypeScript
/// `configure`, it builds in place (`"tree": "."`) and turns rebasing off.
pub fn configure(w: &World, patches: &[&str], extra: Extra) {
    let mut defaults = json!({ "rebase": "off", "tree": "." });
    merge(&mut defaults, &extra.list);
    write_list(
        w,
        patches,
        Extra {
            list: defaults,
            ..extra
        },
    );
}

/// `configure` with the default build directory (`../clone-debaser`, not
/// recorded yet).
pub fn configure_tree(w: &World, patches: &[&str], extra: Extra) {
    let mut defaults = json!({ "rebase": "off" });
    merge(&mut defaults, &extra.list);
    write_list(
        w,
        patches,
        Extra {
            list: defaults,
            ..extra
        },
    );
}

/// `configure` without a `rebase` mode, so the default (`all`) applies.
pub fn configure_own(w: &World, patches: &[&str], extra: Extra) {
    let mut defaults = json!({ "tree": "." });
    merge(&mut defaults, &extra.list);
    write_list(
        w,
        patches,
        Extra {
            list: defaults,
            ..extra
        },
    );
}

fn merge(into: &mut Value, set: &Value) {
    let Some(set) = set.as_object() else {
        panic!("patch list keys must be an object: {set}");
    };
    let obj = into.as_object_mut().expect("an object");
    for (k, v) in set {
        obj.insert(k.clone(), v.clone());
    }
}

fn write_list(w: &World, patches: &[&str], extra: Extra) {
    use debaser::core::patchlist::{Patch, Upstream, create};
    use debaser::plugins::sources::parse::parse;
    let mut list = create(Upstream {
        repo: UPSTREAM_REPO.into(),
        remote: "upstream".into(),
        branch: "main".into(),
        pin: None,
    });
    list.patches = patches
        .iter()
        .map(|arg| Patch {
            source: parse(arg, UPSTREAM_REPO).unwrap_or_else(|e| panic!("{arg}: {e:?}")),
            description: format!("about {arg}"),
            added: "2026-11-04".into(),
            substitution: None,
            pin: None,
            acceptance: None,
        })
        .collect();
    let mut doc = serde_json::to_value(&list).unwrap();
    let obj = doc.as_object_mut().unwrap();
    for (k, v) in extra.list.as_object().unwrap() {
        if v.is_null() {
            obj.remove(k);
        } else {
            obj.insert(k.clone(), v.clone());
        }
    }
    for (arg, keys) in &extra.patch {
        let i = patches
            .iter()
            .position(|p| p == arg)
            .unwrap_or_else(|| panic!("no patch {arg}"));
        let patch = obj["patches"][i].as_object_mut().unwrap();
        for (k, v) in keys.as_object().expect("patch keys must be an object") {
            patch.insert(k.clone(), v.clone());
        }
    }
    let dir = dir_of(w);
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("patches.json"),
        serde_json::to_string_pretty(&doc).unwrap() + "\n",
    )
    .unwrap();
    match &extra.recipe {
        Some(recipe) => fs::write(dir.join("recipe.toml"), recipe_text(recipe, &extra.raw)).unwrap(),
        None => {
            let _ = fs::remove_file(dir.join("recipe.toml"));
        }
    }
}

/// Reads the patch list as JSON.
pub fn list_json(w: &World) -> Value {
    serde_json::from_str(&read(dir_of(w).join("patches.json"))).unwrap()
}

/// Changes the patch list as a user would by hand: `edit` gets its JSON.
pub fn edit_list(w: &World, edit: impl FnOnce(&mut Map<String, Value>)) {
    let mut doc = list_json(w);
    edit(doc.as_object_mut().unwrap());
    fs::write(
        dir_of(w).join("patches.json"),
        serde_json::to_string_pretty(&doc).unwrap() + "\n",
    )
    .unwrap();
}

/// What a run of the binary printed and returned. On a terminal, `out` holds
/// everything the terminal showed (with `\r\n` turned into `\n`) and `err`
/// is empty.
#[derive(Debug)]
pub struct Run {
    pub code: i32,
    pub out: String,
    pub err: String,
}

impl Run {
    /// Standard output and standard error together.
    pub fn all(&self) -> String {
        format!("{}{}", self.out, self.err)
    }
}

/// Options of `run_with`.
#[derive(Default)]
pub struct With {
    /// Run on a terminal (100 columns, 40 rows, `NO_COLOR=1` unless `live`)
    /// and type these answers, each once the output has been quiet for 400 ms.
    /// Without them the run has no terminal, so debaser asks nothing.
    pub answers: Option<Vec<String>>,
    /// The working directory, relative to the world root (default the clone).
    pub cwd: Option<String>,
    /// Extra environment.
    pub env: Vec<(String, String)>,
    /// Seconds before the run is killed (default 300).
    pub timeout: Option<u64>,
    /// Run on a terminal of 100 columns and 40 rows that takes colors, so
    /// `build`, `rebase` and `continue` show the live view (drawn once per
    /// event under the test hooks); the output is the terminal's, escapes and all.
    pub live: bool,
    /// The binary to run instead of the one cargo built for the tests (the
    /// smoke test runs the release build, T118).
    pub binary: Option<PathBuf>,
    /// With `answers`: type each answer only once the output contains this
    /// text too, not just after a quiet terminal (the scenarios' `answer_after`).
    pub answer_after: Option<String>,
}

impl With {
    /// On a terminal that answers with `answers`.
    pub fn answers(answers: &[&str]) -> With {
        With {
            answers: Some(answers.iter().map(|s| s.to_string()).collect()),
            ..Default::default()
        }
    }

    /// On a terminal that takes colors: the live view.
    pub fn live() -> With {
        With {
            live: true,
            ..Default::default()
        }
    }

    /// Started in `cwd` (relative to the world root, or absolute below it).
    pub fn cwd(w: &World, cwd: &Path) -> With {
        let rel = cwd.strip_prefix(&w.root).unwrap_or(cwd);
        With {
            cwd: Some(rel.display().to_string()),
            ..Default::default()
        }
    }
}

/// Terminal output without its escape sequences (`Bun.stripANSI`).
pub fn unpainted(text: &str) -> String {
    regex_lite::Regex::new(r"\x1b\][^\x07\x1b]*(?:\x07|\x1b\\)|\x1b\[[0-9;?]*[ -/]*[@-~]|\x1b[78]")
        .unwrap()
        .replace_all(text, "")
        .into_owned()
}

/// `debaser <args>` in the clone.
pub fn run(w: &mut World, args: &[&str]) -> Run {
    run_with(w, With::default(), args)
}

/// `debaser <args>` with options.
pub fn run_with(w: &mut World, o: With, args: &[&str]) -> Run {
    // Each run starts a minute after the one before, as runs at the
    // TypeScript suite's ticking clock did, so report directories differ.
    w.clock += 60_000;
    let mut inv = Invocation::new(args);
    inv.cwd = o.cwd;
    inv.env = o.env.into_iter().collect();
    // Generous: the whole binary runs its builds in parallel, and some tests
    // run dozens of steps and harness calls.
    inv.timeout = Duration::from_secs(o.timeout.unwrap_or(300));
    if let Some(answers) = o.answers {
        inv.tty = Some((100, 40));
        inv.answers = answers;
        inv.answer_after = o.answer_after;
        // With `live` too, the answers are typed below the live view.
        if !o.live {
            inv.env.insert("NO_COLOR".into(), "1".into());
        }
    } else if o.live {
        inv.tty = Some((100, 40));
    }
    let program = o.binary.unwrap_or_else(|| PathBuf::from(env!("CARGO_BIN_EXE_debaser")));
    let outcome = w
        .run(&program, &inv)
        .unwrap_or_else(|e| panic!("debaser {}: {e}", args.join(" ")));
    let code = match outcome.status {
        Status::Code(c) => c,
        Status::Signal(s) => 128 + s,
        Status::TimedOut => panic!("debaser {} timed out", args.join(" ")),
    };
    let text = |b: &[u8]| String::from_utf8_lossy(b).into_owned();
    let result = match &outcome.pty {
        Some(pty) => Run {
            code,
            out: text(pty).replace("\r\n", "\n"),
            err: String::new(),
        },
        None => Run {
            code,
            out: text(&outcome.stdout),
            err: text(&outcome.stderr),
        },
    };
    if std::env::var("DEBASER_TEST_DEBUG").is_ok() {
        eprintln!("[{} -> {}]\n{}{}", args.join(" "), result.code, result.out, result.err);
    }
    result
}

/// The run state, when a run is stopped or running.
pub fn state(w: &World) -> Option<debaser::core::runstate::RunState> {
    debaser::core::runstate::load_run(&dir_of(w)).unwrap_or_else(|e| panic!("run.json: {e:?}"))
}

/// HEAD of the clone.
pub fn head(w: &World) -> String {
    git(w, &w.clone, &["rev-parse", "HEAD"])
}

/// The first-parent subjects of `range` in the clone, newest first.
pub fn subjects(w: &World, range: &str) -> Vec<String> {
    git(w, &w.clone, &["log", "--format=%s", "--first-parent", range])
        .lines()
        .map(str::to_string)
        .collect()
}

/// `reports/latest`.
pub fn latest(w: &World) -> PathBuf {
    dir_of(w).join("reports/latest")
}

/// The handoff files of the latest report, sorted.
pub fn handoffs(w: &World) -> Vec<String> {
    let dir = latest(w).join("handoffs");
    let mut names: Vec<String> = fs::read_dir(&dir)
        .map(|d| {
            d.flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    names
}

/// One merge the stub build wrote: the patch it brought in.
#[derive(Debug, PartialEq, Eq)]
pub struct Stamp {
    pub source: String,
    pub commit: String,
    pub description: String,
}

impl Stamp {
    pub fn new(source: &str, commit: &str, description: &str) -> Stamp {
        Stamp {
            source: source.into(),
            commit: commit.into(),
            description: description.into(),
        }
    }
}

/// The build output the stub build wrote at `path`, installed: each merge as
/// the patch it brought in.
pub fn stamped_at(path: &Path) -> Vec<Stamp> {
    read(path)
        .lines()
        .filter(|l| !l.is_empty())
        .map(|line| {
            let (parents, subject) = line.split_once('\t').unwrap_or((line, ""));
            let rest = subject.strip_prefix("Merge ").unwrap_or("");
            let (source, description) = rest.split_once(": ").unwrap_or(("", ""));
            Stamp {
                source: source.into(),
                commit: parents.split(' ').nth(1).unwrap_or("").into(),
                description: description.into(),
            }
        })
        .collect()
}

/// The installed build output of a world built in place.
pub fn stamped(w: &World) -> Vec<Stamp> {
    stamped_at(&install_path(w))
}

static HARNESS_SEQ: AtomicU64 = AtomicU64::new(0);

/// A stub harness: a script that logs its calls and runs `body`.
pub struct Harness {
    pub bin: PathBuf,
    pub path: PathBuf,
}

impl Harness {
    /// The patch list's `harness.command`.
    pub fn command(&self) -> Value {
        json!([self.path.display().to_string(), "{prompt_file}"])
    }

    /// The patch list's `harness` with this command and `more` keys.
    pub fn config(&self, more: Value) -> Value {
        let mut h = json!({ "command": self.command() });
        merge(&mut h, &more);
        h
    }

    /// How often the harness was called.
    pub fn calls(&self) -> usize {
        fs::read_to_string(self.bin.join("calls"))
            .map(|t| t.lines().filter(|l| !l.is_empty()).count())
            .unwrap_or(0)
    }

    /// The arguments of the last call (with `KEEP_ARGS`).
    pub fn argv(&self) -> Vec<String> {
        read(self.bin.join("argv"))
            .lines()
            .filter(|l| !l.is_empty())
            .map(str::to_string)
            .collect()
    }
}

/// A stub harness in the world whose script runs `body`.
pub fn stub_harness(w: &World, body: &str) -> Harness {
    let bin = w
        .root
        .join(format!("harness-{}", HARNESS_SEQ.fetch_add(1, Ordering::Relaxed) + 1));
    fs::create_dir_all(&bin).unwrap();
    let path = bin.join("harness");
    fs::write(
        &path,
        format!("#!/bin/sh\necho call >> \"{}/calls\"\n{body}\n", bin.display()),
    )
    .unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    Harness { bin, path }
}

/// Resolves each conflicted file with the incoming side.
pub fn take_theirs() -> &'static str {
    harness_script("take_theirs").unwrap()
}

/// Replaces each `.txt` file that says BROKEN with `fixed`.
pub fn fix_broken() -> &'static str {
    harness_script("fix_broken").unwrap()
}

/// A claude stream with one text block and token usage.
pub fn claude_stream() -> &'static str {
    harness_script("claude_stream").unwrap()
}

/// Keeps the harness's arguments in `<bin>/argv`.
pub fn keep_args() -> &'static str {
    harness_script("keep_args").unwrap()
}

/// Two own branches, `left` and `right`, that conflict in `base.txt`.
pub fn conflicting(w: &mut World) {
    branch(w, "left", &[("base.txt", "one\nLEFT\nthree\n")]);
    branch(w, "right", &[("base.txt", "one\nRIGHT\nthree\n")]);
}

/// `base.txt` with its middle line set to `word`.
pub fn conflicting_line(word: &str) -> String {
    format!("one\n{word}\nthree\n")
}

/// The fork's bare repository.
pub fn fork(w: &World) -> PathBuf {
    w.github.join("me/widget.git")
}

/// The commit `rev` names in the clone, if any.
pub fn tip(w: &World, rev: &str) -> Option<String> {
    try_git(
        w,
        &w.clone,
        &["rev-parse", "-q", "--verify", &format!("{rev}^{{commit}}")],
    )
}

/// Whether `rev` lacks upstream main's tip.
pub fn behind_upstream(w: &World, rev: &str) -> bool {
    try_git(w, &w.clone, &["merge-base", "--is-ancestor", "upstream/main", rev]).is_none()
}

/// The rebase backup of own branch `name`.
pub fn backup_of(w: &World, name: &str) -> Option<String> {
    tip(w, &format!("refs/debaser/rebase-backup/{name}"))
}

/// The commit of branch `name` on the fork.
pub fn on_fork(w: &World, name: &str) -> String {
    let fork = fork(w).display().to_string();
    git(w, &w.clone, &["ls-remote", &fork, &format!("refs/heads/{name}")])
        .split('\t')
        .next()
        .unwrap_or("")
        .to_string()
}

/// The refs a run must never touch: own branches and every repository on
/// the GitHub stand-in.
pub fn refs(w: &World) -> String {
    let mut out = vec![git(
        w,
        &w.clone,
        &[
            "for-each-ref",
            "--format=%(refname) %(objectname)",
            "refs/heads/mine",
            "refs/heads/other",
        ],
    )];
    for repo in ["acme/widget", "other/widget", "me/widget"] {
        let bare = w.github.join(format!("{repo}.git"));
        out.push(if bare.exists() {
            git(w, &w.clone, &["ls-remote", &bare.display().to_string()])
        } else {
            String::new()
        });
    }
    out.join("\n")
}

/// The `ls-remote` line of `refs/heads/<name>` in the bare repository `bare`
/// (`<commit>\trefs/heads/<name>`), or "".
pub fn ls_remote(w: &World, bare: &Path, name: &str) -> String {
    git(
        w,
        &w.clone,
        &["ls-remote", &bare.display().to_string(), &format!("refs/heads/{name}")],
    )
}

/// The bare repository others consume the published branch from
/// (`<root>/github/team/widget.git`), created on first use and added to the
/// clone as remote `downstream`.
pub fn downstream(w: &World) -> PathBuf {
    let bare = w.github.join("team/widget.git");
    if !bare.exists() {
        fs::create_dir_all(&bare).unwrap();
        git(w, &bare, &["init", "-q", "--bare", "-b", "main"]);
        git(
            w,
            &w.clone,
            &["remote", "add", "downstream", &bare.display().to_string()],
        );
    }
    bare
}

/// Sets the patch list's publish target, as a user would by hand; `None` for
/// the remote leaves it out (the default, `origin`).
pub fn set_publish(w: &World, remote: Option<&str>, branch: &str) {
    edit_list(w, |list| {
        let mut target = Map::new();
        if let Some(remote) = remote {
            target.insert("remote".into(), json!(remote));
        }
        target.insert("branch".into(), json!(branch));
        list.insert("publish".into(), Value::Object(target));
    });
}

static FRESH: AtomicU64 = AtomicU64::new(0);

/// A new empty directory `<name>-<n>` below the world root (the TypeScript
/// suite's `fresh`). One counter for every module, so no two hand out the
/// same directory.
pub fn fresh(w: &World, name: &str) -> PathBuf {
    let dir = w
        .root
        .join(format!("{name}-{}", FRESH.fetch_add(1, Ordering::Relaxed) + 1));
    fs::create_dir_all(&dir).unwrap();
    dir
}

/// A path as text.
pub fn text(p: &Path) -> String {
    p.display().to_string()
}

/// A gh answer for an open PR from `head`.
pub fn pr_from(title: &str, head: &str) -> GhAnswer {
    GhAnswer {
        head: Some(head.into()),
        ..gh("OPEN", title)
    }
}

/// Adds a worktree of `name` at `<fresh name>/tree`.
pub fn checked_out(w: &World, name: &str) -> PathBuf {
    let tree = fresh(w, name).join("tree");
    git(w, &w.clone, &["worktree", "add", "-q", &text(&tree), name]);
    tree
}

/// The other machine (the world's seed clone) fetches own branch `branch`
/// from the fork, rebases it onto upstream's tip and force-pushes it back, as
/// a debaser run there would; the commit it pushed. Upstream must have moved
/// since the branch was made, or the rebase changes nothing.
pub fn other_machine_rebases(w: &World, branch: &str) -> String {
    on_the_other_machine(w, branch, |w| {
        git(w, &w.seed, &["rebase", "-q", "main"]);
    })
}

/// `ctx.txt` as upstream has it before [`upstream_changes_next_to`]: nine
/// lines, line 5 the one an own branch changes (spec 011, US2).
pub const CONTEXT: &str = "1\n2\n3\n4\n5\n6\n7\n8\n9\n";

/// Upstream changes line 3 of `ctx.txt`, a context line of own branch
/// `branch`'s change to line 5, and the other machine rebases `branch` onto
/// it: the rebased commit adds and removes the same lines between other
/// context lines (spec 011, US2). The commit it pushed.
pub fn upstream_changes_next_to(w: &mut World, branch: &str) -> String {
    upstream_moves(w, &[("ctx.txt", "1\n2\nTHREE\n4\n5\n6\n7\n8\n9\n")]);
    other_machine_rebases(w, branch)
}

/// The other machine adds one commit of `f` to own branch `branch` on the
/// fork; the commit it pushed.
pub fn other_machine_commits(w: &World, branch: &str, f: Files, message: &str) -> String {
    on_the_other_machine(w, branch, |w| {
        commit(w, &w.seed, f, message);
    })
}

/// Fetches `branch` from the fork into the seed, detached, runs `change`
/// there, force-pushes the result and goes back to the seed's `main`.
fn on_the_other_machine(w: &World, branch: &str, change: impl FnOnce(&World)) -> String {
    let fork = text(&fork(w));
    git(w, &w.seed, &["fetch", "-q", &fork, branch]);
    git(w, &w.seed, &["checkout", "-q", "--detach", "FETCH_HEAD"]);
    change(w);
    let pushed = git(w, &w.seed, &["rev-parse", "HEAD"]);
    git(
        w,
        &w.seed,
        &["push", "-q", "-f", &fork, &format!("HEAD:refs/heads/{branch}")],
    );
    git(w, &w.seed, &["checkout", "-q", "main"]);
    pushed
}

/// A `pre-receive` hook in the bare repository `bare` that prints `text` and
/// refuses every push (spec 013), as `protect` in `publish.rs` does.
pub fn refuse_pushes(bare: &Path, text: &str) {
    let hook = bare.join("hooks/pre-receive");
    fs::create_dir_all(hook.parent().unwrap()).unwrap();
    fs::write(&hook, format!("#!/bin/sh\necho '{text}' >&2\nexit 1\n")).unwrap();
    fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
}

/// Lets `bare` take pushes again.
pub fn take_pushes(bare: &Path) {
    let _ = fs::remove_file(bare.join("hooks/pre-receive"));
}

/// Two own branches pushed to the fork and behind upstream, `one` an older
/// copy of origin's (the other machine rebased it), and a fork that refuses
/// every push (spec 013).
pub fn refusing_world() -> World {
    let mut w = world();
    for name in ["one", "two"] {
        let file = format!("{name}.txt");
        branch(&mut w, name, &[(file.as_str(), "mine\n")]);
        git(&w, &w.clone, &["push", "-q", "origin", name]);
    }
    upstream_moves(&mut w, &[("up.txt", "up\n")]);
    other_machine_rebases(&w, "one");
    configure_own(&w, &["one", "two"], Extra::default());
    refuse_pushes(&fork(&w), "refused for the test");
    w
}
