//! The test world (port of `tests/support/world.ts`, research R18): a GitHub
//! stand-in of bare repositories under `<root>/github`, an upstream
//! `acme/widget` with one base commit, a fork `me/widget`, and a clone with
//! the remotes `upstream` and `origin`; a fake `gh`, stub steps and stub
//! harnesses. Unlike the TypeScript world, debaser runs as a separate binary.
//!
//! Two worlds built from the same actions have the same commit ids: the
//! identity is fixed and `GIT_AUTHOR_DATE`/`GIT_COMMITTER_DATE` come from the
//! scenario clock, for the world's own commits and for debaser's.
//!
//! No helper writes debaser state files. The local recipe is the user's own
//! file, and the patch list edits (`patch_list`, `patch`, `stub_harness`)
//! change a patch list that debaser created, the way a user edits it by hand,
//! with the key names of the binary's format.

use serde::Deserialize;
use std::collections::{BTreeMap, VecDeque};
use std::fs;
use std::io::{Read as _, Write as _};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use super::pty::{Pty, Read};

pub const UPSTREAM_REPO: &str = "acme/widget";
/// 2026-11-04T10:00:00Z, the TypeScript world's clock.
pub const DEFAULT_CLOCK: u64 = 1_793_786_400_000;
/// Every world root has this many bytes (when the base allows it), so paths
/// that a live view cuts to the terminal width cut at the same place in every
/// world, on every machine.
const ROOT_LEN: usize = 44;
/// How long a terminal must stay quiet before the next answer is typed.
const ANSWER_IDLE: Duration = Duration::from_millis(400);
/// How long the output may stay open after the binary exited.
const DRAIN_IDLE: Duration = Duration::from_millis(300);

type Res<T> = Result<T, String>;

/// Which state and recipe formats a binary reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    /// debaser 0.1.x, the TypeScript reference.
    V1,
    /// The Rust port.
    V2,
}

/// What `gh` is on the world's `PATH`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum GhMode {
    /// A fake that answers `gh pr view` from the `stub_gh` answers and fails
    /// for any other PR.
    #[default]
    Stub,
    /// A `gh` that always fails, so PR state comes from ancestry.
    None,
    /// No `gh` at all.
    Missing,
    /// A `gh` that is not logged in, unavailable for the rest of the run.
    NotLoggedIn,
    /// A `gh` that answers the first lookup like the stub, then is not logged
    /// in for the rest of the run: unavailable partway through.
    GoneAfterFirst,
}

/// A text in both formats; the world picks the one of its binary.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Variants {
    pub v1: String,
    pub v2: String,
}

impl Variants {
    pub fn of(&self, format: Format) -> &str {
        match format {
            Format::V1 => &self.v1,
            Format::V2 => &self.v2,
        }
    }
}

/// Files to commit: `files`, or the shorthand `file` (with `text`, default
/// `"<file>\n"`); `as` names the commit for later actions (`"@<name>"`).
#[derive(Clone, Debug, Default)]
pub struct Change {
    pub files: BTreeMap<String, String>,
    pub file: Option<String>,
    pub text: Option<String>,
    pub message: Option<String>,
    pub name: Option<String>,
}

impl Change {
    fn files(&self) -> Res<BTreeMap<String, String>> {
        let mut files = self.files.clone();
        match (&self.file, &self.text) {
            (Some(file), text) => {
                files.insert(file.clone(), text.clone().unwrap_or_else(|| format!("{file}\n")));
            }
            (None, Some(_)) => return Err("`text` needs `file`".into()),
            (None, None) => {}
        }
        if files.is_empty() {
            return Err("the change names no files (`files` or `file`)".into());
        }
        Ok(files)
    }
}

/// Defines an action struct with the fields of a [`Change`] plus its own.
macro_rules! change_action {
    ($(#[$doc:meta])* $name:ident { $($(#[$fdoc:meta])* $field:ident : $ty:ty),* $(,)? }) => {
        $(#[$doc])*
        #[derive(Clone, Debug, Deserialize)]
        #[serde(deny_unknown_fields)]
        pub struct $name {
            $($(#[$fdoc])* pub $field: $ty,)*
            #[serde(default)]
            pub files: BTreeMap<String, String>,
            pub file: Option<String>,
            pub text: Option<String>,
            pub message: Option<String>,
            #[serde(rename = "as")]
            pub name_as: Option<String>,
        }
        impl $name {
            pub fn change(&self) -> Change {
                Change {
                    files: self.files.clone(),
                    file: self.file.clone(),
                    text: self.text.clone(),
                    message: self.message.clone(),
                    name: self.name_as.clone(),
                }
            }
        }
    };
}

change_action!(
    /// A commit published as `refs/pull/<number>/head` on `<github>/<repo>.git`.
    PullRequest {
        /// default `acme/widget`
        repo: Option<String>,
        number: u32,
    }
);
change_action!(
    /// An own PR: branch `name` pushed to the fork and published as upstream's
    /// `refs/pull/<number>/head`; no local branch is left.
    OwnPullRequest { number: u32, name: String }
);
change_action!(
    /// A branch published on `<github>/<repo>.git`.
    ForkBranch {
        /// default `other/widget`
        repo: Option<String>,
        name: String,
    }
);
change_action!(
    /// A branch in the clone off `from` (default `upstream/main`), pushed to
    /// the fork with `push = true`.
    OwnBranch {
        name: String,
        from: Option<String>,
        push: Option<bool>,
    }
);
change_action!(
    /// A commit on upstream's `main`.
    UpstreamMoves {}
);

/// One answer of the fake `gh`, keyed by `owner/repo#n`.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GhAnswer {
    pub state: String,
    pub title: String,
    pub body: Option<String>,
    /// a commit id, or `@<name>` of a named commit
    pub merge_commit: Option<String>,
    /// `owner/repo:branch`, the PR's head repository and branch
    pub head: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Empty {}

/// A stub harness: a script that logs each call, configured as the patch
/// list's `harness` (once the patch list exists).
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StubHarness {
    /// `take_theirs`, `fix_broken`, `claude_stream`, `keep_args`, in order
    #[serde(default)]
    pub script: Vec<String>,
    /// more shell lines, after the scripts
    pub body: Option<String>,
    pub kind: Option<String>,
    pub attempts: Option<u32>,
    pub timeout: Option<f64>,
}

/// `false` switches a recipe table off, a table sets it.
#[derive(Clone, Debug, Deserialize)]
#[serde(untagged)]
pub enum Toggle<T> {
    Off(bool),
    On(T),
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ArtifactSpec {
    pub path: String,
    pub install_to: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DependenciesSpec {
    pub step: String,
    #[serde(default)]
    pub when_changed: Vec<String>,
    pub marker: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PromptSpec {
    pub text: Option<String>,
    pub file: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StepChange {
    pub run: Option<Vec<String>>,
    pub parser: Option<String>,
    pub timeout: Option<f64>,
    pub before: Option<String>,
    pub after: Option<String>,
}

/// One recipe step, with v2 names (`{artifact}` in `run`).
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StubStep {
    pub name: String,
    pub run: Vec<String>,
    pub parser: Option<String>,
    pub timeout: Option<f64>,
    pub before: Option<String>,
    pub after: Option<String>,
}

/// Changes to the stub recipe (written as the local recipe).
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StubSteps {
    /// changes to the named stub steps
    #[serde(default)]
    pub steps: BTreeMap<String, StepChange>,
    /// steps added at the end
    #[serde(default)]
    pub add_steps: Vec<StubStep>,
    pub artifact: Option<Toggle<ArtifactSpec>>,
    pub dependencies: Option<Toggle<DependenciesSpec>>,
    pub after_install: Option<Vec<String>>,
    #[serde(default)]
    pub prompts: BTreeMap<String, PromptSpec>,
}

/// Makes stub step `name` fail while a `.txt` file contains `word` (default
/// `BROKEN`), or always with `always = true`.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BreakStep {
    pub name: String,
    pub word: Option<String>,
    pub always: Option<bool>,
}

/// Delays every `git fetch` whose arguments contain `remote` by `ms`.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RemoteDelay {
    pub remote: String,
    pub ms: u64,
}

/// Makes `git --version` report `version`.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitVersion {
    pub version: String,
}

/// Sets keys of the patch entry at `index` (1-based, as `list` counts).
#[derive(Clone, Debug, Deserialize)]
pub struct PatchEdit {
    pub index: usize,
    #[serde(flatten)]
    pub set: toml::Table,
}

/// Writes `text` to `path`, relative to the world root.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WriteFile {
    pub path: String,
    pub text: String,
}

/// Runs `script` with `sh -c` in `cwd` (relative to the root, default the
/// clone). It must not write debaser state files.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Shell {
    pub cwd: Option<String>,
    pub script: String,
}

/// A world action: a `[[setup]]` entry, or an entry of a run's `setup`.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    PullRequest(PullRequest),
    OwnPullRequest(OwnPullRequest),
    ForkBranch(ForkBranch),
    OwnBranch(OwnBranch),
    UpstreamMoves(UpstreamMoves),
    StubGh(BTreeMap<String, GhAnswer>),
    NoGh(Empty),
    StubHarness(StubHarness),
    StubSteps(StubSteps),
    BreakStep(BreakStep),
    RemoteDelay(RemoteDelay),
    GitVersion(GitVersion),
    /// commits `.debaser/recipe.toml` to upstream's `main`
    RepoRecipe(Variants),
    /// sets top-level keys of the patch list (v2 names)
    PatchList(toml::Table),
    Patch(PatchEdit),
    Write(WriteFile),
    Shell(Shell),
}

/// The local recipe the stub steps make (`steps = "stub"`), kept in v2 terms
/// and written in the binary's format.
#[derive(Clone, Debug)]
pub struct StubRecipe {
    pub steps: Vec<StubStep>,
    pub artifact: Option<ArtifactSpec>,
    pub dependencies: Option<DependenciesSpec>,
    pub after_install: Option<Vec<String>>,
    pub prompts: Vec<(String, PromptSpec)>,
}

fn step(name: &str, run: &[&str]) -> StubStep {
    StubStep {
        name: name.into(),
        run: run.iter().map(|s| s.to_string()).collect(),
        parser: None,
        timeout: None,
        before: None,
        after: None,
    }
}

impl Default for StubRecipe {
    /// `stubSteps` of the TypeScript world: typecheck fails while a `.txt`
    /// file says BROKEN, build writes the first-parent merges (parents, then
    /// subject) to the artifact.
    fn default() -> Self {
        StubRecipe {
            steps: vec![
                step("install", &["true"]),
                step("typecheck", &["sh", "-c", "! grep -rqs BROKEN --include=*.txt ."]),
                step("test", &["true"]),
                step(
                    "build",
                    &[
                        "sh",
                        "-c",
                        "base=$(git rev-parse -q --verify upstream/main || git rev-parse -q --verify origin/main) && mkdir -p \"$(dirname \"$1\")\" && git log --merges --first-parent --reverse --format=%P%x09%s \"$base..HEAD\" > \"$1\"",
                        "build",
                        "{artifact}",
                    ],
                ),
            ],
            artifact: Some(ArtifactSpec {
                path: "out/build".into(),
                install_to: "dist/widget-custom".into(),
            }),
            dependencies: Some(DependenciesSpec {
                step: "install".into(),
                when_changed: vec!["package.json".into()],
                marker: Some("node_modules".into()),
            }),
            after_install: None,
            prompts: Vec::new(),
        }
    }
}

/// A TOML string (JSON's escapes are valid TOML basic-string escapes).
fn tstr(s: &str) -> String {
    serde_json::to_string(s).expect("strings serialize")
}

fn tarr(items: &[String]) -> String {
    format!("[{}]", items.iter().map(|s| tstr(s)).collect::<Vec<_>>().join(", "))
}

/// A number as JavaScript's `String(n)` writes it.
fn tnum(n: f64) -> String {
    if n.fract() == 0.0 && n.abs() < 1e15 {
        format!("{}", n as i64)
    } else {
        format!("{n}")
    }
}

impl StubRecipe {
    pub fn apply(&mut self, change: &StubSteps) -> Res<()> {
        for (name, c) in &change.steps {
            let s = self
                .steps
                .iter_mut()
                .find(|s| &s.name == name)
                .ok_or_else(|| format!("stub_steps: no stub step named {name}"))?;
            if let Some(run) = &c.run {
                s.run = run.clone();
            }
            s.parser = c.parser.clone().or(s.parser.take());
            s.timeout = c.timeout.or(s.timeout);
            s.before = c.before.clone().or(s.before.take());
            s.after = c.after.clone().or(s.after.take());
        }
        self.steps.extend(change.add_steps.iter().cloned());
        match &change.artifact {
            Some(Toggle::Off(false)) => self.artifact = None,
            Some(Toggle::Off(true)) => return Err("stub_steps: artifact = true has no meaning".into()),
            Some(Toggle::On(a)) => self.artifact = Some(a.clone()),
            None => {}
        }
        match &change.dependencies {
            Some(Toggle::Off(false)) => self.dependencies = None,
            Some(Toggle::Off(true)) => return Err("stub_steps: dependencies = true has no meaning".into()),
            Some(Toggle::On(d)) => self.dependencies = Some(d.clone()),
            None => {}
        }
        if let Some(after) = &change.after_install {
            self.after_install = Some(after.clone());
        }
        for (name, p) in &change.prompts {
            if p.text.is_some() == p.file.is_some() {
                return Err(format!("stub_steps: prompts.{name} needs exactly one of text and file"));
            }
            self.prompts.retain(|(n, _)| n != name);
            self.prompts.push((name.clone(), p.clone()));
        }
        Ok(())
    }

    /// The recipe text for a binary of `format`.
    pub fn render(&self, format: Format) -> String {
        let run = |s: &StubStep| -> Vec<String> {
            match format {
                Format::V1 => s.run.iter().map(|a| a.replace("{artifact}", "{output}")).collect(),
                Format::V2 => s.run.clone(),
            }
        };
        let mut out: Vec<String> = Vec::new();
        match format {
            Format::V1 => {
                out.push("steps_replace = true".into());
                if let Some(after) = &self.after_install {
                    out.push(format!("after_build = {}", tarr(after)));
                }
                out.push(String::new());
                if let Some(d) = &self.dependencies {
                    out.push("[install]".into());
                    out.push(format!("step = {}", tstr(&d.step)));
                    out.push(format!("triggers = {}", tarr(&d.when_changed)));
                    if let Some(m) = &d.marker {
                        out.push(format!("marker = {}", tstr(m)));
                    }
                    out.push(String::new());
                }
                if let Some(a) = &self.artifact {
                    out.push("[artifact]".into());
                    out.push(format!("output = {}", tstr(&a.path)));
                    out.push(format!("install = {}", tstr(&a.install_to)));
                    out.push(String::new());
                }
                if !self.prompts.is_empty() {
                    out.push("[prompts]".into());
                    for (name, p) in &self.prompts {
                        let value = p.text.as_ref().or(p.file.as_ref()).expect("checked in apply");
                        out.push(format!("{name} = {}", tstr(value)));
                    }
                    out.push(String::new());
                }
            }
            Format::V2 => {
                out.push("version = 2".into());
                out.push("replace_steps = true".into());
                out.push(String::new());
                if let Some(d) = &self.dependencies {
                    out.push("[dependencies]".into());
                    out.push(format!("step = {}", tstr(&d.step)));
                    out.push(format!("when_changed = {}", tarr(&d.when_changed)));
                    if let Some(m) = &d.marker {
                        out.push(format!("marker = {}", tstr(m)));
                    }
                    out.push(String::new());
                }
                if self.artifact.is_some() || self.after_install.is_some() {
                    out.push("[artifact]".into());
                    if let Some(a) = &self.artifact {
                        out.push(format!("path = {}", tstr(&a.path)));
                        out.push(format!("install_to = {}", tstr(&a.install_to)));
                    }
                    if let Some(after) = &self.after_install {
                        out.push(format!("after_install = {}", tarr(after)));
                    }
                    out.push(String::new());
                }
                for (name, p) in &self.prompts {
                    out.push(format!("[prompts.{name}]"));
                    match (&p.text, &p.file) {
                        (Some(text), _) => out.push(format!("text = {}", tstr(text))),
                        (None, Some(file)) => out.push(format!("file = {}", tstr(file))),
                        (None, None) => unreachable!("checked in apply"),
                    }
                    out.push(String::new());
                }
            }
        }
        for s in &self.steps {
            out.push("[[steps]]".into());
            out.push(format!("name = {}", tstr(&s.name)));
            out.push(format!("run = {}", tarr(&run(s))));
            if let Some(p) = &s.parser {
                out.push(format!("parser = {}", tstr(p)));
            }
            if let Some(t) = s.timeout {
                out.push(format!("timeout = {}", tnum(t)));
            }
            if let Some(b) = &s.before {
                out.push(format!("before = {}", tstr(b)));
            }
            if let Some(a) = &s.after {
                out.push(format!("after = {}", tstr(a)));
            }
            out.push(String::new());
        }
        out.join("\n")
    }
}

/// The stub harness scripts of the TypeScript world.
pub fn harness_script(name: &str) -> Res<&'static str> {
    Ok(match name {
        "take_theirs" => {
            "for f in $(git diff --name-only --diff-filter=U); do git checkout -q --theirs -- \"$f\"; done"
        }
        "fix_broken" => "for f in $(grep -rl BROKEN --include=*.txt .); do echo fixed > \"$f\"; done",
        "claude_stream" => concat!(
            "echo '{\"type\":\"assistant\",\"message\":{\"content\":[{\"type\":\"text\",\"text\":\"Keeping both import blocks.\"}]}}'\n",
            "echo '{\"type\":\"result\",\"subtype\":\"success\",\"usage\":{\"input_tokens\":1200,\"cache_creation_input_tokens\":300,\"cache_read_input_tokens\":49500,\"output_tokens\":7400}}'"
        ),
        "keep_args" => "printf '%s\\n' \"$@\" > \"$(dirname \"$0\")/argv\"",
        other => {
            return Err(format!(
                "stub_harness: unknown script {other} (take_theirs, fix_broken, claude_stream, keep_args)"
            ));
        }
    })
}

/// `s` in single quotes for `sh`.
fn shq(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// The file name the fake `gh` reads for `owner/repo#n`: what
/// `tr 'A-Z' 'a-z' | sed 's/[^a-z0-9][^a-z0-9]*/-/g'` makes of it.
pub fn gh_key(key: &str) -> String {
    let mut out = String::new();
    let mut gap = false;
    for b in key.bytes() {
        let b = b.to_ascii_lowercase();
        if b.is_ascii_lowercase() || b.is_ascii_digit() {
            out.push(b as char);
            gap = false;
        } else if !gap {
            out.push('-');
            gap = true;
        }
    }
    out
}

/// A pending edit of the patch list, applied once debaser created it.
#[derive(Clone, Debug)]
enum Edit {
    Top(serde_json::Map<String, serde_json::Value>),
    Patch(usize, serde_json::Map<String, serde_json::Value>),
}

/// A terminal resize during a run, after the `after_event`-th frame.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Resize {
    pub after_event: usize,
    pub cols: u16,
    pub rows: u16,
    /// a file (relative to the world root) created right after the resize,
    /// for a stub step that holds the binary until the terminal has its new size
    #[serde(default)]
    pub touch: Option<String>,
}

/// A signal sent during a run: after the `event`-th frame of the live view
/// (terminal runs only), or once the output contains `text`.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InterruptAfter {
    pub event: Option<usize>,
    pub text: Option<String>,
    /// `INT`, `TERM` or `HUP`
    pub signal: String,
    /// to the binary's process group instead of the binary alone
    #[serde(default)]
    pub group: bool,
}

impl InterruptAfter {
    pub fn signal_number(&self) -> Res<i32> {
        Ok(match self.signal.trim_start_matches("SIG") {
            "INT" => libc::SIGINT,
            "TERM" => libc::SIGTERM,
            "HUP" => libc::SIGHUP,
            other => return Err(format!("interrupt_after: unknown signal {other} (INT, TERM, HUP)")),
        })
    }

    pub fn check(&self, tty: bool) -> Res<()> {
        self.signal_number()?;
        match (self.event, &self.text) {
            (Some(_), None) if !tty => Err("interrupt_after: event counts live-view frames and needs tty".into()),
            (Some(_), None) | (None, Some(_)) => Ok(()),
            _ => Err("interrupt_after: give exactly one of event and text".into()),
        }
    }
}

/// One run of a binary in the world.
#[derive(Clone, Debug)]
pub struct Invocation {
    pub args: Vec<String>,
    /// run on a pseudo-terminal of (cols, rows)
    pub tty: Option<(u16, u16)>,
    /// lines typed when asked (on a terminal), or fed to stdin
    pub answers: Vec<String>,
    /// on a terminal, each answer also waits until the output since the
    /// previous answer contains this text (its question)
    pub answer_after: Option<String>,
    /// extra environment, after the test hooks
    pub env: BTreeMap<String, String>,
    /// set the parity test hooks (clock, frames, one fetch at a time)
    pub hooks: bool,
    /// the working directory, relative to the root (default: the clone)
    pub cwd: Option<String>,
    pub resize: Vec<Resize>,
    pub interrupt: Option<InterruptAfter>,
    pub timeout: Duration,
}

impl Invocation {
    pub fn new(args: &[&str]) -> Invocation {
        Invocation {
            args: args.iter().map(|s| s.to_string()).collect(),
            tty: None,
            answers: Vec::new(),
            answer_after: None,
            env: BTreeMap::new(),
            hooks: true,
            cwd: None,
            resize: Vec::new(),
            interrupt: None,
            timeout: Duration::from_secs(120),
        }
    }
}

/// How a run ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Code(i32),
    Signal(i32),
    TimedOut,
}

impl Status {
    /// The text of a recorded `.code` file.
    pub fn text(&self) -> String {
        match self {
            Status::Code(c) => c.to_string(),
            Status::Signal(s) => format!("signal {s}"),
            Status::TimedOut => "timeout".into(),
        }
    }

    pub fn code(&self) -> Option<i32> {
        match self {
            Status::Code(c) => Some(*c),
            _ => None,
        }
    }

    fn of(status: ExitStatus, timed_out: bool) -> Status {
        if timed_out {
            Status::TimedOut
        } else if let Some(code) = status.code() {
            Status::Code(code)
        } else {
            Status::Signal(status.signal().unwrap_or(0))
        }
    }
}

/// What a run produced.
#[derive(Clone, Debug)]
pub struct Outcome {
    pub status: Status,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    /// the terminal's bytes, for terminal runs
    pub pty: Option<Vec<u8>>,
    /// (offset in `pty`, cols, rows) of each resize
    pub resizes: Vec<(usize, u16, u16)>,
    /// live-view frames seen (synchronized-output starts)
    pub frames: usize,
}

const FRAME: &[u8] = b"\x1b[?2026h";

/// Frames in `out` that start at or after `from - 7` (the part a new read
/// may have completed).
fn count_frames(out: &[u8], from: usize) -> usize {
    let start = from.saturating_sub(FRAME.len() - 1);
    out[start..].windows(FRAME.len()).filter(|w| *w == FRAME).count()
}

fn contains(hay: &[u8], needle: &[u8]) -> bool {
    !needle.is_empty() && hay.windows(needle.len()).any(|w| w == needle)
}

fn which(name: &str, path: &str) -> Option<PathBuf> {
    path.split(':')
        .filter(|d| !d.is_empty())
        .map(|d| Path::new(d).join(name))
        .find(|p| {
            p.metadata()
                .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        })
}

fn write_exec(path: &Path, text: &str) -> Res<()> {
    fs::write(path, text).map_err(|e| format!("{}: {e}", path.display()))?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).map_err(|e| format!("{}: {e}", path.display()))
}

/// A fresh root of [`ROOT_LEN`] bytes: (canonical, as created).
fn scratch() -> Res<(PathBuf, PathBuf)> {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let base = std::env::var("DEBASER_PARITY_TMP").unwrap_or_else(|_| "/tmp".into());
    let canonical_base = fs::canonicalize(&base).map_err(|e| format!("{base}: {e}"))?;
    let mut name = format!(
        "dbw-{}-{}-",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed) + 1
    );
    let room = ROOT_LEN.saturating_sub(canonical_base.as_os_str().len() + 1);
    while name.len() < room {
        name.push('x');
    }
    let root = canonical_base.join(&name);
    if root.exists() {
        fs::remove_dir_all(&root).map_err(|e| format!("{}: {e}", root.display()))?;
    }
    fs::create_dir(&root).map_err(|e| format!("{}: {e}", root.display()))?;
    Ok((root, Path::new(&base).join(name)))
}

/// A test world on disk; removed on drop unless `DEBASER_PARITY_KEEP=1`.
pub struct World {
    /// the root, canonical
    pub root: PathBuf,
    /// the root as created, when it differs (macOS `/tmp`)
    alias: PathBuf,
    pub github: PathBuf,
    pub upstream: PathBuf,
    pub seed: PathBuf,
    pub clone: PathBuf,
    pub format: Format,
    pub clock: u64,
    env: BTreeMap<String, String>,
    base_path: String,
    real_git: PathBuf,
    gh: GhMode,
    names: BTreeMap<String, String>,
    stub: Option<StubRecipe>,
    delays: Vec<(String, u64)>,
    git_version: Option<String>,
    /// where the `git` wrapper logs each call debaser makes, one line each
    git_log: Option<PathBuf>,
    pending: Vec<Edit>,
    keep: bool,
}

impl Drop for World {
    fn drop(&mut self) {
        if !self.keep {
            let _ = fs::remove_dir_all(&self.root);
        }
    }
}

impl World {
    /// A world for a binary of `format` with the default clock.
    pub fn new(format: Format) -> Res<World> {
        World::with_clock(format, DEFAULT_CLOCK)
    }

    pub fn with_clock(format: Format, clock: u64) -> Res<World> {
        let (root, alias) = scratch()?;
        let base_path = std::env::var("PATH").unwrap_or_else(|_| "/usr/bin:/bin".into());
        let real_git = which("git", &base_path).ok_or("git is not on PATH")?;
        let date = format!("@{} +0000", clock / 1000);
        let env: BTreeMap<String, String> = [
            ("HOME", root.join("home").display().to_string()),
            ("TMPDIR", root.join("tmp").display().to_string()),
            ("TZ", "UTC".into()),
            ("LC_ALL", "C".into()),
            ("TERM", "xterm-256color".into()),
            ("DEBASER_GITHUB", format!("file://{}", root.join("github").display())),
            ("DEBASER_DIR", String::new()),
            ("GIT_AUTHOR_DATE", date.clone()),
            ("GIT_COMMITTER_DATE", date),
            ("GIT_CONFIG_NOSYSTEM", "1".into()),
            // On macOS, git composes its arguments when this is on, and `git init`
            // turns it on there. A merge message with combining marks then gets
            // other bytes, and so another commit ID, than on Linux.
            ("GIT_CONFIG_COUNT", "1".into()),
            ("GIT_CONFIG_KEY_0", "core.precomposeunicode".into()),
            ("GIT_CONFIG_VALUE_0", "false".into()),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v))
        .collect();
        let mut w = World {
            github: root.join("github"),
            upstream: root.join("github/acme/widget.git"),
            seed: root.join("seed"),
            clone: root.join("clone"),
            root,
            alias,
            format,
            clock,
            env,
            base_path,
            real_git,
            gh: GhMode::Stub,
            names: BTreeMap::new(),
            stub: None,
            delays: Vec::new(),
            git_version: None,
            git_log: None,
            pending: Vec::new(),
            keep: std::env::var("DEBASER_PARITY_KEEP").is_ok_and(|v| v == "1"),
        };
        for dir in ["bin", "home", "tmp", "gh"] {
            fs::create_dir_all(w.root.join(dir)).map_err(|e| e.to_string())?;
        }
        w.write_tools()?;
        let fork = w.github.join("me/widget.git");
        for bare in [w.upstream.clone(), fork.clone()] {
            fs::create_dir_all(&bare).map_err(|e| e.to_string())?;
            w.git(&bare, &["init", "-q", "--bare", "-b", "main"])?;
        }
        fs::create_dir(&w.seed).map_err(|e| e.to_string())?;
        let seed = w.seed.clone();
        w.git(&seed, &["init", "-q", "-b", "main"])?;
        w.identity(&seed)?;
        w.commit(
            &seed,
            &BTreeMap::from([
                ("base.txt".into(), "one\ntwo\nthree\n".into()),
                ("package.json".into(), "{}\n".into()),
                (".gitignore".into(), "dist/\nout/\n".into()),
            ]),
            "base",
        )?;
        let upstream = w.upstream.display().to_string();
        w.git(&seed, &["remote", "add", "origin", &upstream])?;
        w.git(&seed, &["push", "-q", "origin", "main"])?;
        let (root, clone) = (w.root.clone(), w.clone.display().to_string());
        w.git(&root, &["clone", "-q", "-o", "upstream", &upstream, &clone])?;
        let clone = w.clone.clone();
        w.identity(&clone)?;
        w.git(&clone, &["remote", "add", "origin", &fork.display().to_string()])?;
        w.git(&clone, &["push", "-q", "origin", "main"])?;
        Ok(w)
    }

    /// The default debaser directory (`DEBASER_DIR` is empty).
    pub fn dir(&self) -> PathBuf {
        self.clone.join(".git/debaser")
    }

    /// Every spelling of the root, for masking.
    pub fn root_forms(&self) -> Vec<String> {
        let mut forms = vec![self.root.display().to_string()];
        if self.alias != self.root {
            forms.push(self.alias.display().to_string());
        }
        forms
    }

    /// Every spelling of `path` (under the root), for masking.
    pub fn forms_of(&self, path: &Path) -> Vec<String> {
        let mut forms = vec![path.display().to_string()];
        if let Ok(rest) = path.strip_prefix(&self.root)
            && self.alias != self.root
        {
            forms.push(self.alias.join(rest).display().to_string());
        }
        forms
    }

    /// The commit named `name` by an action's `as`.
    pub fn sha(&self, name: &str) -> Res<&str> {
        self.names
            .get(name)
            .map(String::as_str)
            .ok_or_else(|| format!("no commit named {name}"))
    }

    /// A commit id, or `@<name>` of a named commit.
    fn resolve(&self, value: &str) -> Res<String> {
        match value.strip_prefix('@') {
            Some(name) => self.sha(name).map(str::to_string),
            None => Ok(value.to_string()),
        }
    }

    /// Runs the world's own git (never a wrapper) in `cwd`.
    pub fn git(&self, cwd: &Path, args: &[&str]) -> Res<String> {
        let out = Command::new(&self.real_git)
            .args(args)
            .current_dir(cwd)
            .env_clear()
            .envs(&self.env)
            .env("PATH", &self.base_path)
            .output()
            .map_err(|e| format!("git {}: {e}", args.join(" ")))?;
        if !out.status.success() {
            return Err(format!(
                "git {}: {}",
                args.join(" "),
                String::from_utf8_lossy(&out.stderr).trim_end()
            ));
        }
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
    }

    fn identity(&self, cwd: &Path) -> Res<()> {
        self.git(cwd, &["config", "user.name", "Test"])?;
        self.git(cwd, &["config", "user.email", "test@example.invalid"])?;
        self.git(cwd, &["config", "commit.gpgsign", "false"])?;
        Ok(())
    }

    fn write_files(&self, cwd: &Path, files: &BTreeMap<String, String>) -> Res<()> {
        for (path, text) in files {
            let full = cwd.join(path);
            if let Some(parent) = full.parent() {
                fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            fs::write(&full, text).map_err(|e| format!("{}: {e}", full.display()))?;
        }
        Ok(())
    }

    /// Commits `files` in `cwd`; returns the commit id.
    pub fn commit(&self, cwd: &Path, files: &BTreeMap<String, String>, message: &str) -> Res<String> {
        self.write_files(cwd, files)?;
        let mut add = vec!["add", "--"];
        add.extend(files.keys().map(String::as_str));
        self.git(cwd, &add)?;
        self.git(cwd, &["commit", "-q", "-m", message])?;
        self.git(cwd, &["rev-parse", "HEAD"])
    }

    fn named(&mut self, change: &Change, sha: String) -> String {
        if let Some(name) = &change.name {
            self.names.insert(name.clone(), sha.clone());
        }
        sha
    }

    /// The bare repository of `repo` on the GitHub stand-in, created on demand.
    fn bare_of(&self, repo: &str) -> Res<PathBuf> {
        let bare = self.github.join(format!("{repo}.git"));
        if !bare.exists() {
            fs::create_dir_all(&bare).map_err(|e| e.to_string())?;
            self.git(&bare, &["init", "-q", "--bare", "-b", "main"])?;
        }
        Ok(bare)
    }

    pub fn pull_request(&mut self, repo: &str, number: u32, change: &Change) -> Res<String> {
        let bare = self.bare_of(repo)?.display().to_string();
        let (seed, upstream) = (self.seed.clone(), self.upstream.display().to_string());
        self.git(&seed, &["fetch", "-q", &upstream, "main"])?;
        self.git(&seed, &["checkout", "-q", "--detach", "FETCH_HEAD"])?;
        let message = change.message.clone().unwrap_or_else(|| format!("pr {number}"));
        let sha = self.commit(&seed, &change.files()?, &message)?;
        self.git(
            &seed,
            &["push", "-q", "-f", &bare, &format!("HEAD:refs/pull/{number}/head")],
        )?;
        self.git(&seed, &["checkout", "-q", "main"])?;
        Ok(self.named(change, sha))
    }

    pub fn fork_branch(&mut self, repo: &str, name: &str, change: &Change) -> Res<String> {
        let bare = self.bare_of(repo)?.display().to_string();
        let seed = self.seed.clone();
        self.git(&seed, &["checkout", "-q", "--detach", "main"])?;
        let message = change.message.clone().unwrap_or_else(|| format!("{name}: change"));
        let sha = self.commit(&seed, &change.files()?, &message)?;
        self.git(&seed, &["push", "-q", "-f", &bare, &format!("HEAD:refs/heads/{name}")])?;
        self.git(&seed, &["checkout", "-q", "main"])?;
        Ok(self.named(change, sha))
    }

    /// A branch in the clone off `from` with the change committed.
    pub fn own_branch(&mut self, name: &str, from: &str, change: &Change) -> Res<String> {
        let clone = self.clone.clone();
        let back = self.git(&clone, &["rev-parse", "--abbrev-ref", "HEAD"])?;
        self.git(&clone, &["checkout", "-q", "-b", name, from])?;
        let message = change.message.clone().unwrap_or_else(|| format!("{name}: change"));
        let sha = self.commit(&clone, &change.files()?, &message)?;
        self.git(&clone, &["checkout", "-q", &back])?;
        Ok(self.named(change, sha))
    }

    pub fn own_pull_request(&mut self, number: u32, name: &str, change: &Change) -> Res<String> {
        let sha = self.own_branch(name, "upstream/main", change)?;
        let (clone, upstream) = (self.clone.clone(), self.upstream.display().to_string());
        self.git(&clone, &["push", "-q", "origin", name])?;
        self.git(
            &clone,
            &["push", "-q", &upstream, &format!("{name}:refs/pull/{number}/head")],
        )?;
        self.git(&clone, &["branch", "-q", "-D", name])?;
        Ok(sha)
    }

    pub fn upstream_moves(&mut self, change: &Change) -> Res<String> {
        let seed = self.seed.clone();
        let message = change.message.clone().unwrap_or_else(|| "upstream moves on".into());
        let sha = self.commit(&seed, &change.files()?, &message)?;
        self.git(&seed, &["push", "-q", "origin", "main"])?;
        Ok(self.named(change, sha))
    }

    /// An annotated tag `name` on `commit` in upstream (`github/acme/widget.git`),
    /// made in the seed and pushed (spec 014).
    pub fn tag(&self, name: &str, commit: &str) -> Res<()> {
        let seed = self.seed.clone();
        self.git(&seed, &["tag", "-a", "-m", name, name, commit])?;
        self.git(&seed, &["push", "-q", "origin", &format!("refs/tags/{name}")])?;
        Ok(())
    }

    /// Moves upstream's tag `name` to `commit` (a forced, annotated retag).
    pub fn move_tag(&self, name: &str, commit: &str) -> Res<()> {
        let seed = self.seed.clone();
        self.git(&seed, &["tag", "-f", "-a", "-m", name, name, commit])?;
        self.git(&seed, &["push", "-q", "-f", "origin", &format!("refs/tags/{name}")])?;
        Ok(())
    }

    /// Writes `<dir>/recipe.toml`, the user's local recipe.
    pub fn write_local_recipe(&self, text: &str) -> Res<()> {
        let dir = self.dir();
        fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        fs::write(dir.join("recipe.toml"), text).map_err(|e| e.to_string())
    }

    /// Starts the stub recipe (`steps = "stub"`) and writes it.
    pub fn use_stub_steps(&mut self) -> Res<()> {
        self.stub.get_or_insert_with(StubRecipe::default);
        self.write_stub()
    }

    fn write_stub(&self) -> Res<()> {
        let stub = self.stub.as_ref().expect("the stub recipe exists");
        self.write_local_recipe(&stub.render(self.format))
    }

    /// Logs every git call debaser makes from now on (the world's own calls
    /// bypass the wrapper), one line of arguments each, starting empty.
    pub fn log_git_calls(&mut self) -> Res<()> {
        let log = self.root.join("git-calls");
        fs::write(&log, "").map_err(|e| format!("{}: {e}", log.display()))?;
        self.git_log = Some(log);
        self.write_tools()
    }

    /// The git calls logged since [`World::log_git_calls`], and clears the log.
    pub fn take_git_calls(&self) -> Res<Vec<String>> {
        let log = self.git_log.as_ref().ok_or("git calls are not logged")?;
        let text = fs::read_to_string(log).map_err(|e| format!("{}: {e}", log.display()))?;
        fs::write(log, "").map_err(|e| format!("{}: {e}", log.display()))?;
        Ok(text.lines().map(str::to_string).collect())
    }

    pub fn set_gh(&mut self, mode: GhMode) -> Res<()> {
        self.gh = mode;
        self.write_tools()
    }

    /// The PR lookups the stub `gh` logged (`repo#number` each), and clears
    /// the log.
    pub fn gh_calls(&self) -> Res<Vec<String>> {
        let log = self.root.join("gh-calls");
        if !log.exists() {
            return Ok(Vec::new());
        }
        let text = fs::read_to_string(&log).map_err(|e| format!("{}: {e}", log.display()))?;
        fs::write(&log, "").map_err(|e| format!("{}: {e}", log.display()))?;
        Ok(text.lines().map(str::to_string).collect())
    }

    /// `<root>/bin/gh` and `<root>/bin/git` for the current settings, and
    /// `PATH` to match.
    fn write_tools(&mut self) -> Res<()> {
        let bin = self.root.join("bin");
        let gh = bin.join("gh");
        let _ = fs::remove_file(&gh);
        match self.gh {
            GhMode::Stub => {
                let answers = self.root.join("gh").display().to_string();
                let calls = self.root.join("gh-calls").display().to_string();
                write_exec(
                    &gh,
                    &format!(
                        "#!/bin/sh\n# gh pr view N --repo R --json ...\nprintf '%s#%s\\n' \"$5\" \"$3\" >> {calls}\nkey=$(printf '%s#%s' \"$5\" \"$3\" | tr 'A-Z' 'a-z' | sed 's/[^a-z0-9][^a-z0-9]*/-/g')\nif [ -f \"{answers}/$key.json\" ]; then cat \"{answers}/$key.json\"; else echo \"GraphQL: Could not resolve to a PullRequest with the number of $3.\" >&2; exit 1; fi\n"
                    ),
                )?;
            }
            GhMode::None => write_exec(&gh, "#!/bin/sh\nexit 1\n")?,
            GhMode::NotLoggedIn => {
                let calls = self.root.join("gh-calls").display().to_string();
                write_exec(
                    &gh,
                    &format!(
                        "#!/bin/sh\nprintf '%s#%s\\n' \"$5\" \"$3\" >> {calls}\necho \"To get started with GitHub CLI, please run: gh auth login\" >&2\nexit 1\n"
                    ),
                )?;
            }
            GhMode::GoneAfterFirst => {
                let answers = self.root.join("gh").display().to_string();
                let calls = self.root.join("gh-calls").display().to_string();
                let gone = self.root.join("gh-gone").display().to_string();
                write_exec(
                    &gh,
                    &format!(
                        "#!/bin/sh\nprintf '%s#%s\\n' \"$5\" \"$3\" >> {calls}\nif [ -f {gone} ]; then echo \"To get started with GitHub CLI, please run: gh auth login\" >&2; exit 1; fi\necho x > {gone}\nkey=$(printf '%s#%s' \"$5\" \"$3\" | tr 'A-Z' 'a-z' | sed 's/[^a-z0-9][^a-z0-9]*/-/g')\nif [ -f \"{answers}/$key.json\" ]; then cat \"{answers}/$key.json\"; else echo \"GraphQL: Could not resolve to a PullRequest with the number of $3.\" >&2; exit 1; fi\n"
                    ),
                )?;
            }
            GhMode::Missing => {}
        }
        let git = bin.join("git");
        let _ = fs::remove_file(&git);
        if self.git_version.is_some() || !self.delays.is_empty() || self.git_log.is_some() {
            let mut script = String::from("#!/bin/sh\n");
            if let Some(log) = &self.git_log {
                script.push_str(&format!(
                    "printf '%s\\n' \"$*\" >> {}\n",
                    shq(&log.display().to_string())
                ));
            }
            if let Some(v) = &self.git_version {
                script.push_str(&format!(
                    "if [ \"$1\" = \"--version\" ] || [ \"$1\" = \"version\" ]; then echo {}; exit 0; fi\n",
                    shq(&format!("git version {v}"))
                ));
            }
            for (remote, ms) in &self.delays {
                script.push_str(&format!(
                    "case \" $* \" in *\" fetch \"*) case \"$*\" in *{}*) sleep {}.{:03} ;; esac ;; esac\n",
                    shq(remote),
                    ms / 1000,
                    ms % 1000
                ));
            }
            script.push_str(&format!("exec {} \"$@\"\n", shq(&self.real_git.display().to_string())));
            write_exec(&git, &script)?;
        }
        let mut path = vec![bin.display().to_string()];
        for (i, entry) in self.base_path.split(':').enumerate() {
            if self.gh == GhMode::Missing && which("gh", entry).is_some() {
                path.push(self.shadow(i, Path::new(entry))?.display().to_string());
            } else {
                path.push(entry.to_string());
            }
        }
        self.env.insert("PATH".into(), path.join(":"));
        Ok(())
    }

    /// A `git` on the world's `PATH` that plays a build ignoring the
    /// anonymous probe's config isolation (spec 014, FR-013): under the
    /// probe's environment, whose mark is `GIT_CONFIG_SYSTEM` at
    /// `/dev/null`, which nothing else sets, its `git config
    /// --show-origin --get-regexp` reports one identity-bearing entry read
    /// from the config file `origin`, as Apple's git reads its
    /// CommandLineTools file despite the variable; every other call goes
    /// to the real git, so only the probe's self-verification sees the
    /// difference.
    pub fn git_ignoring_the_isolation(&self, origin: &Path) -> Res<()> {
        let git = self.root.join("bin/git");
        write_exec(
            &git,
            &format!(
                "#!/bin/sh\n\
                 if [ \"${{GIT_CONFIG_SYSTEM:-}}\" = /dev/null ] && [ \"$1\" = config ]; then\n\
                 \tprintf 'file:%s\\tcredential.helper osxkeychain\\n' {}\n\
                 \texit 0\n\
                 fi\n\
                 exec {} \"$@\"\n",
                shq(&origin.display().to_string()),
                shq(&self.real_git.display().to_string()),
            ),
        )
    }

    /// A copy of `dir` (as symlinks) without `gh`.
    fn shadow(&self, i: usize, dir: &Path) -> Res<PathBuf> {
        let shadow = self.root.join(format!("path-{i}"));
        if !shadow.exists() {
            fs::create_dir(&shadow).map_err(|e| e.to_string())?;
            for entry in fs::read_dir(dir)
                .map_err(|e| format!("{}: {e}", dir.display()))?
                .flatten()
            {
                if entry.file_name() != "gh" {
                    let _ = std::os::unix::fs::symlink(entry.path(), shadow.join(entry.file_name()));
                }
            }
        }
        Ok(shadow)
    }

    fn stub_gh(&mut self, answers: &BTreeMap<String, GhAnswer>) -> Res<()> {
        if self.gh != GhMode::Stub {
            self.set_gh(GhMode::Stub)?;
        }
        for (key, a) in answers {
            let merge = match &a.merge_commit {
                Some(m) => serde_json::json!({ "oid": self.resolve(m)? }),
                None => serde_json::Value::Null,
            };
            let mut doc = serde_json::json!({
                "state": a.state,
                "title": a.title,
                "body": a.body.clone().unwrap_or_default(),
                "url": format!("https://github.com/{}", key.replace('#', "/pull/")),
                "mergeCommit": merge,
            });
            if let Some(head) = &a.head {
                let (owner, rest) = head.split_once('/').ok_or("stub_gh: head must be owner/repo:branch")?;
                let (name, branch) = rest.split_once(':').ok_or("stub_gh: head must be owner/repo:branch")?;
                let obj = doc.as_object_mut().expect("an object");
                obj.insert("headRepositoryOwner".into(), serde_json::json!({ "login": owner }));
                obj.insert("headRepository".into(), serde_json::json!({ "name": name }));
                obj.insert("headRefName".into(), serde_json::json!(branch));
            }
            let path = self.root.join("gh").join(format!("{}.json", gh_key(key)));
            fs::write(&path, doc.to_string()).map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    fn stub_harness(&mut self, h: &StubHarness) -> Res<()> {
        let dir = self.root.join("harness");
        fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let mut body = Vec::new();
        for name in &h.script {
            body.push(harness_script(name)?.to_string());
        }
        body.extend(h.body.clone());
        let path = dir.join("harness");
        write_exec(
            &path,
            &format!(
                "#!/bin/sh\necho call >> \"{}/calls\"\n{}\n",
                dir.display(),
                body.join("\n")
            ),
        )?;
        let mut harness = serde_json::Map::new();
        harness.insert(
            "command".into(),
            serde_json::json!([path.display().to_string(), "{prompt_file}"]),
        );
        if let Some(kind) = &h.kind {
            harness.insert("kind".into(), serde_json::json!(kind));
        }
        if let Some(n) = h.attempts {
            harness.insert("attempts".into(), serde_json::json!(n));
        }
        if let Some(t) = h.timeout {
            harness.insert("timeout".into(), serde_json::json!(t));
        }
        let mut top = serde_json::Map::new();
        top.insert("harness".into(), serde_json::Value::Object(harness));
        self.pending.push(Edit::Top(top));
        self.apply_pending()
    }

    /// How often the stub harness was called.
    pub fn harness_calls(&self) -> usize {
        fs::read_to_string(self.root.join("harness/calls"))
            .map(|t| t.lines().count())
            .unwrap_or(0)
    }

    /// The arguments of the stub harness's last call (with `keep_args`).
    pub fn harness_argv(&self) -> Vec<String> {
        fs::read_to_string(self.root.join("harness/argv"))
            .map(|t| t.lines().filter(|l| !l.is_empty()).map(str::to_string).collect())
            .unwrap_or_default()
    }

    /// A top-level patch list key in the binary's format.
    fn key_for(&self, key: &str) -> String {
        match (self.format, key) {
            (Format::V1, "base_recipe") => "recipe".into(),
            (Format::V1, "timeout") => "timeoutSeconds".into(),
            _ => key.into(),
        }
    }

    fn convert(&self, value: serde_json::Value, depth: usize) -> serde_json::Value {
        match value {
            serde_json::Value::Object(map) if depth == 0 => {
                serde_json::Value::Object(map.into_iter().map(|(k, v)| (self.key_for(&k), v)).collect())
            }
            other => other,
        }
    }

    /// Applies the patch list edits waiting for debaser to create the file.
    pub fn apply_pending(&mut self) -> Res<()> {
        let path = self.dir().join("patches.json");
        if self.pending.is_empty() || !path.exists() {
            return Ok(());
        }
        let text = fs::read_to_string(&path).map_err(|e| e.to_string())?;
        let mut doc: serde_json::Value = serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
        for edit in std::mem::take(&mut self.pending) {
            match edit {
                Edit::Top(set) => {
                    for (k, v) in set {
                        let v = if k == "harness" { self.convert(v, 0) } else { v };
                        doc[self.key_for(&k)] = v;
                    }
                }
                Edit::Patch(index, set) => {
                    let patch = doc["patches"]
                        .get_mut(index.wrapping_sub(1))
                        .ok_or_else(|| format!("patch: the patch list has no patch {index}"))?;
                    for (k, v) in set {
                        patch[k] = v;
                    }
                }
            }
        }
        let text = serde_json::to_string_pretty(&doc).map_err(|e| e.to_string())? + "\n";
        fs::write(&path, text).map_err(|e| e.to_string())
    }

    fn json_of(table: &toml::Table) -> Res<serde_json::Map<String, serde_json::Value>> {
        match serde_json::to_value(table).map_err(|e| e.to_string())? {
            serde_json::Value::Object(map) => Ok(map),
            _ => Err("expected a table".into()),
        }
    }

    /// Applies one world action.
    pub fn apply(&mut self, action: &Action) -> Res<()> {
        match action {
            Action::PullRequest(a) => {
                self.pull_request(a.repo.as_deref().unwrap_or(UPSTREAM_REPO), a.number, &a.change())?;
            }
            Action::OwnPullRequest(a) => {
                self.own_pull_request(a.number, &a.name, &a.change())?;
            }
            Action::ForkBranch(a) => {
                self.fork_branch(a.repo.as_deref().unwrap_or("other/widget"), &a.name, &a.change())?;
            }
            Action::OwnBranch(a) => {
                self.own_branch(&a.name, a.from.as_deref().unwrap_or("upstream/main"), &a.change())?;
                if a.push == Some(true) {
                    let clone = self.clone.clone();
                    self.git(&clone, &["push", "-q", "origin", &a.name])?;
                }
            }
            Action::UpstreamMoves(a) => {
                self.upstream_moves(&a.change())?;
            }
            Action::StubGh(answers) => self.stub_gh(answers)?,
            Action::NoGh(_) => self.set_gh(GhMode::None)?,
            Action::StubHarness(h) => self.stub_harness(h)?,
            Action::StubSteps(change) => {
                self.stub.get_or_insert_with(StubRecipe::default).apply(change)?;
                self.write_stub()?;
            }
            Action::BreakStep(b) => {
                let word = b.word.clone().unwrap_or_else(|| "BROKEN".into());
                let run = if b.always == Some(true) {
                    vec!["false".to_string()]
                } else {
                    vec![
                        "sh".into(),
                        "-c".into(),
                        format!("! grep -rqs {word} --include=*.txt ."),
                    ]
                };
                let change = StubSteps {
                    steps: BTreeMap::from([(
                        b.name.clone(),
                        StepChange {
                            run: Some(run),
                            ..Default::default()
                        },
                    )]),
                    ..Default::default()
                };
                self.stub.get_or_insert_with(StubRecipe::default).apply(&change)?;
                self.write_stub()?;
            }
            Action::RemoteDelay(d) => {
                self.delays.push((d.remote.clone(), d.ms));
                self.write_tools()?;
            }
            Action::GitVersion(v) => {
                self.git_version = Some(v.version.clone());
                self.write_tools()?;
            }
            Action::RepoRecipe(v) => {
                let change = Change {
                    files: BTreeMap::from([(".debaser/recipe.toml".into(), v.of(self.format).to_string())]),
                    message: Some("recipe".into()),
                    ..Default::default()
                };
                self.upstream_moves(&change)?;
            }
            Action::PatchList(set) => {
                self.pending.push(Edit::Top(Self::json_of(set)?));
                self.apply_pending()?;
            }
            Action::Patch(p) => {
                self.pending.push(Edit::Patch(p.index, Self::json_of(&p.set)?));
                self.apply_pending()?;
            }
            Action::Write(f) => {
                self.write_files(&self.root.clone(), &BTreeMap::from([(f.path.clone(), f.text.clone())]))?;
            }
            Action::Shell(s) => {
                let cwd = self.root.join(s.cwd.as_deref().unwrap_or("clone"));
                let out = Command::new("/bin/sh")
                    .args(["-c", &s.script])
                    .current_dir(&cwd)
                    .env_clear()
                    .envs(&self.env)
                    .output()
                    .map_err(|e| format!("shell: {e}"))?;
                if !out.status.success() {
                    return Err(format!(
                        "shell: {}: {}",
                        s.script,
                        String::from_utf8_lossy(&out.stderr).trim_end()
                    ));
                }
            }
        }
        Ok(())
    }

    /// The environment of a run.
    pub fn run_env(&self, inv: &Invocation) -> BTreeMap<String, String> {
        let mut env = self.env.clone();
        if inv.hooks {
            env.insert("DEBASER_TEST_CLOCK".into(), self.clock.to_string());
            env.insert("DEBASER_TEST_FRAMES".into(), "events".into());
            // One fetch at a time fetches exactly as 0.1.2 did;
            // DEBASER_PARITY_FETCH_JOBS runs the suite with the pool instead.
            let jobs = std::env::var("DEBASER_PARITY_FETCH_JOBS").unwrap_or_else(|_| "1".into());
            env.insert("DEBASER_TEST_FETCH_JOBS".into(), jobs);
        }
        env.extend(inv.env.clone());
        env
    }

    /// The directory a run starts in.
    pub fn cwd_of(&self, inv: &Invocation) -> PathBuf {
        inv.cwd
            .as_deref()
            .map(|c| self.root.join(c))
            .unwrap_or_else(|| self.clone.clone())
    }

    /// Runs `program` in the world.
    pub fn run(&self, program: &Path, inv: &Invocation) -> Res<Outcome> {
        if let Some(i) = &inv.interrupt {
            i.check(inv.tty.is_some())?;
        }
        if !inv.resize.is_empty() && inv.tty.is_none() {
            return Err("resize needs tty".into());
        }
        if inv.answer_after.is_some() && inv.tty.is_none() {
            return Err("answer_after needs tty".into());
        }
        let env = self.run_env(inv);
        let cwd = self.cwd_of(inv);
        match inv.tty {
            Some((cols, rows)) => self.run_pty(program, inv, &cwd, &env, cols, rows),
            None => self.run_plain(program, inv, &cwd, &env),
        }
    }

    fn run_plain(&self, program: &Path, inv: &Invocation, cwd: &Path, env: &BTreeMap<String, String>) -> Res<Outcome> {
        let mut child = Command::new(program)
            .args(&inv.args)
            .current_dir(cwd)
            .env_clear()
            .envs(env)
            .stdin(if inv.answers.is_empty() {
                Stdio::null()
            } else {
                Stdio::piped()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .process_group(0)
            .spawn()
            .map_err(|e| format!("{}: {e}", program.display()))?;
        if let Some(mut stdin) = child.stdin.take() {
            let text: String = inv.answers.iter().map(|a| format!("{a}\n")).collect();
            let _ = stdin.write_all(text.as_bytes());
        }
        let (tx, rx) = mpsc::channel();
        let buffers = [Arc::new(Mutex::new(Vec::new())), Arc::new(Mutex::new(Vec::new()))];
        let pipes: [Box<dyn std::io::Read + Send>; 2] = [
            Box::new(child.stdout.take().expect("piped")),
            Box::new(child.stderr.take().expect("piped")),
        ];
        for (mut pipe, buffer) in pipes.into_iter().zip(buffers.iter().cloned()) {
            let tx = tx.clone();
            std::thread::spawn(move || {
                let mut chunk = [0u8; 8192];
                while let Ok(n) = pipe.read(&mut chunk) {
                    if n == 0 {
                        break;
                    }
                    buffer.lock().unwrap().extend_from_slice(&chunk[..n]);
                }
                let _ = tx.send(());
            });
        }
        let pid = child.id() as i32;
        let start = Instant::now();
        let (mut interrupted, mut timed_out) = (false, false);
        let status = loop {
            if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
                break status;
            }
            if let Some(i) = inv.interrupt.as_ref().filter(|_| !interrupted)
                && let Some(text) = &i.text
                && buffers.iter().any(|b| contains(&b.lock().unwrap(), text.as_bytes()))
            {
                // SAFETY: kill and killpg take plain integers.
                unsafe {
                    if i.group {
                        libc::killpg(pid, i.signal_number()?);
                    } else {
                        libc::kill(pid, i.signal_number()?);
                    }
                }
                interrupted = true;
            }
            if start.elapsed() > inv.timeout && !timed_out {
                // SAFETY: as above.
                unsafe { libc::killpg(pid, libc::SIGKILL) };
                timed_out = true;
            }
            std::thread::sleep(Duration::from_millis(5));
        };
        for _ in 0..2 {
            if rx.recv_timeout(Duration::from_secs(5)).is_err() {
                break;
            }
        }
        let take = |b: &Arc<Mutex<Vec<u8>>>| std::mem::take(&mut *b.lock().unwrap());
        Ok(Outcome {
            status: Status::of(status, timed_out),
            stdout: take(&buffers[0]),
            stderr: take(&buffers[1]),
            pty: None,
            resizes: Vec::new(),
            frames: 0,
        })
    }

    fn run_pty(
        &self,
        program: &Path,
        inv: &Invocation,
        cwd: &Path,
        env: &BTreeMap<String, String>,
        cols: u16,
        rows: u16,
    ) -> Res<Outcome> {
        let mut pty =
            Pty::spawn(program, &inv.args, cwd, env, cols, rows).map_err(|e| format!("{}: {e}", program.display()))?;
        let mut out = Vec::new();
        let mut buf = vec![0u8; 65536];
        let mut frames = 0;
        let mut answers: VecDeque<&String> = inv.answers.iter().collect();
        let mut resizes: VecDeque<&Resize> = inv.resize.iter().collect();
        let mut resized = Vec::new();
        let (mut interrupted, mut timed_out, mut closed) = (false, false, false);
        let mut status = None;
        let start = Instant::now();
        let mut last = Instant::now();
        // The output must grow past this length before an answer is typed.
        let mut echoed_until = 0;
        loop {
            if closed {
                std::thread::sleep(Duration::from_millis(5));
            } else {
                match pty
                    .read(&mut buf, Duration::from_millis(10))
                    .map_err(|e| e.to_string())?
                {
                    Read::Data(n) => {
                        let from = out.len();
                        out.extend_from_slice(&buf[..n]);
                        frames += count_frames(&out, from);
                        last = Instant::now();
                    }
                    Read::Closed => closed = true,
                    Read::Idle => {}
                }
            }
            if status.is_none() {
                status = pty.try_wait().map_err(|e| e.to_string())?;
                if status.is_some() {
                    last = Instant::now();
                }
            }
            if status.is_some() {
                if closed || last.elapsed() >= DRAIN_IDLE {
                    break;
                }
                continue;
            }
            while let Some(r) = resizes.front().filter(|r| frames >= r.after_event) {
                pty.resize(r.cols, r.rows).map_err(|e| e.to_string())?;
                resized.push((out.len(), r.cols, r.rows));
                if let Some(touch) = &r.touch {
                    let path = self.root.join(touch);
                    fs::write(&path, b"").map_err(|e| format!("resize touch {}: {e}", path.display()))?;
                }
                resizes.pop_front();
            }
            if let Some(i) = inv.interrupt.as_ref().filter(|_| !interrupted) {
                let due = match (i.event, &i.text) {
                    (Some(n), _) => frames >= n,
                    (None, Some(text)) => contains(&out, text.as_bytes()),
                    (None, None) => false,
                };
                if due {
                    pty.kill(i.signal_number()?, i.group);
                    interrupted = true;
                }
            }
            // The next answer waits for output beyond the echo of the one
            // before (the terminal echoes `<answer>\r\n` at once): git work
            // between an answer and the next question can be quiet for longer
            // than ANSWER_IDLE, and an answer typed then lands before its question.
            // With `answer_after`, the question's text must have come too.
            if !closed
                && out.len() > echoed_until
                && last.elapsed() >= ANSWER_IDLE
                && inv
                    .answer_after
                    .as_ref()
                    .is_none_or(|text| contains(&out[echoed_until..], text.as_bytes()))
                && let Some(answer) = answers.pop_front()
            {
                pty.write(format!("{answer}\n").as_bytes()).map_err(|e| e.to_string())?;
                echoed_until = out.len() + answer.len() + 2;
                last = Instant::now();
            }
            if start.elapsed() > inv.timeout && !timed_out {
                pty.kill(libc::SIGKILL, true);
                timed_out = true;
            }
        }
        let status = status.expect("the loop ends after the exit");
        Ok(Outcome {
            status: Status::of(status, timed_out),
            stdout: Vec::new(),
            stderr: Vec::new(),
            pty: Some(out),
            resizes: resized,
            frames,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn change(file: &str, text: &str) -> Change {
        Change {
            file: Some(file.into()),
            text: Some(text.into()),
            ..Default::default()
        }
    }

    /// Port of `tests/support/world.test.ts`.
    #[test]
    fn the_test_world_publishes_pr_heads_and_fork_branches() {
        let mut w = World::new(Format::V2).unwrap();
        let pr = w.pull_request("acme/widget", 1, &change("pr1.txt", "x\n")).unwrap();
        let fork = w
            .fork_branch("other/widget", "topic", &change("topic.txt", "y\n"))
            .unwrap();
        let clone = w.clone.clone();
        let upstream = w.upstream.display().to_string();
        assert!(
            w.git(&clone, &["ls-remote", &upstream, "refs/pull/1/head"])
                .unwrap()
                .starts_with(&pr)
        );
        let other = format!("file://{}/other/widget.git", w.github.display());
        assert!(
            w.git(&clone, &["ls-remote", &other, "refs/heads/topic"])
                .unwrap()
                .starts_with(&fork)
        );
        let mine = w
            .own_branch("mine", "upstream/main", &change("mine.txt", "z\n"))
            .unwrap();
        assert_eq!(mine.len(), 40);
        assert!(mine.bytes().all(|b| b.is_ascii_hexdigit()));
    }

    #[test]
    fn two_worlds_from_the_same_actions_have_the_same_commit_ids() {
        let ids = |format| {
            let mut w = World::new(format).unwrap();
            let pr = w.pull_request("acme/widget", 3, &change("a.txt", "a\n")).unwrap();
            let up = w.upstream_moves(&change("b.txt", "b\n")).unwrap();
            (pr, up, w.root.as_os_str().len())
        };
        let (a, b) = (ids(Format::V1), ids(Format::V2));
        assert_eq!(a, b);
    }

    #[test]
    fn every_root_has_the_same_length() {
        let (a, b) = (World::new(Format::V1).unwrap(), World::new(Format::V2).unwrap());
        assert_ne!(a.root, b.root);
        assert_eq!(a.root.as_os_str().len(), ROOT_LEN);
        assert_eq!(b.root.as_os_str().len(), ROOT_LEN);
    }

    #[test]
    fn the_fake_gh_answers_stubbed_prs_and_fails_for_others() {
        let mut w = World::new(Format::V2).unwrap();
        let squash = w
            .upstream_moves(&Change {
                name: Some("squash".into()),
                ..change("pr3.txt", "three\n")
            })
            .unwrap();
        let answers: BTreeMap<String, GhAnswer> = toml::from_str(
            r#""acme/widget#3" = { state = "MERGED", title = "merged one", merge_commit = "@squash", head = "me/widget:topic" }"#,
        )
        .unwrap();
        w.apply(&Action::StubGh(answers)).unwrap();
        let gh = |n: &str| {
            Command::new("gh")
                .args(["pr", "view", n, "--repo", "Acme/Widget", "--json", "state"])
                .env_clear()
                .envs(&w.env)
                .output()
                .unwrap()
        };
        let out = gh("3");
        assert!(out.status.success());
        let doc: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(doc["state"], "MERGED");
        assert_eq!(doc["mergeCommit"]["oid"], serde_json::json!(squash));
        assert_eq!(doc["url"], "https://github.com/acme/widget/pull/3");
        assert_eq!(doc["headRefName"], "topic");
        assert!(!gh("4").status.success());
        w.set_gh(GhMode::Missing).unwrap();
        let missing = Command::new("sh")
            .args(["-c", "command -v gh"])
            .env_clear()
            .envs(&w.env)
            .output()
            .unwrap();
        assert!(
            !missing.status.success(),
            "gh still found at {}",
            String::from_utf8_lossy(&missing.stdout)
        );
        let git = Command::new("sh")
            .args(["-c", "command -v git"])
            .env_clear()
            .envs(&w.env)
            .output()
            .unwrap();
        assert!(git.status.success());
    }

    #[test]
    fn the_git_wrapper_reports_an_old_version_and_still_runs_git() {
        let mut w = World::new(Format::V2).unwrap();
        w.apply(&Action::GitVersion(GitVersion {
            version: "2.37.0".into(),
        }))
        .unwrap();
        // debaser fetches upstream by remote name and sources by URL; the
        // delay matches either as text in the fetch's arguments.
        w.apply(&Action::RemoteDelay(RemoteDelay {
            remote: "upstream".into(),
            ms: 400,
        }))
        .unwrap();
        let run = |args: &[&str]| {
            Command::new("git")
                .args(args)
                .current_dir(&w.clone)
                .env_clear()
                .envs(&w.env)
                .output()
                .unwrap()
        };
        assert_eq!(run(&["--version"]).stdout, b"git version 2.37.0\n");
        let start = Instant::now();
        assert!(run(&["fetch", "-q", "upstream"]).status.success());
        assert!(start.elapsed() >= Duration::from_millis(400));
        assert!(run(&["rev-parse", "HEAD"]).status.success());
    }

    #[test]
    fn the_stub_recipe_is_a_valid_v2_local_recipe() {
        let mut stub = StubRecipe::default();
        stub.apply(
            &toml::from_str(
                r#"
            after_install = ["sh", "-c", "echo installed"]
            steps.test = { run = ["sh", "-c", "! grep -rqs FAILTEST --include=*.txt ."], timeout = 30 }
            prompts.conflict = { text = "resolve it" }
            add_steps = [{ name = "lint", run = ["true"], after = "typecheck" }]
            "#,
            )
            .unwrap(),
        )
        .unwrap();
        let v2 = stub.render(Format::V2);
        let file =
            debaser::recipes::validate::parse_recipe(&v2, "recipe.toml", debaser::recipes::validate::LayerKind::Local)
                .unwrap_or_else(|e| panic!("{e:?}\n{v2}"));
        assert_eq!(file.steps.map(|s| s.len()), Some(5));
        assert!(v2.contains("\"{artifact}\""));
        let v1 = stub.render(Format::V1);
        assert!(v1.contains("\"{output}\"") && v1.contains("steps_replace = true") && v1.contains("after_build = "));
        assert!(v1.starts_with("steps_replace = true\nafter_build"));
    }

    #[test]
    fn patch_list_edits_wait_for_the_file_and_use_the_binarys_key_names() {
        for (format, recipe_key, timeout_key) in [
            (Format::V1, "recipe", "timeoutSeconds"),
            (Format::V2, "base_recipe", "timeout"),
        ] {
            let mut w = World::new(format).unwrap();
            let set: toml::Table = toml::from_str("base_recipe = \"bun-ts\"\nrebase = \"off\"").unwrap();
            w.apply(&Action::PatchList(set)).unwrap();
            w.apply(&Action::StubHarness(StubHarness {
                script: vec!["take_theirs".into(), "keep_args".into()],
                timeout: Some(5.0),
                ..Default::default()
            }))
            .unwrap();
            let path = w.dir().join("patches.json");
            assert!(!path.exists());
            fs::create_dir_all(w.dir()).unwrap();
            fs::write(&path, "{\"version\": 1, \"patches\": [{\"description\": \"x\"}]}\n").unwrap();
            w.apply(&Action::Patch(toml::from_str("index = 1\npin = \"abc\"").unwrap()))
                .unwrap();
            let doc: serde_json::Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
            assert_eq!(doc[recipe_key], "bun-ts");
            assert_eq!(doc["rebase"], "off");
            assert_eq!(doc["harness"][timeout_key], 5.0);
            assert_eq!(doc["harness"]["command"][1], "{prompt_file}");
            assert_eq!(doc["patches"][0]["pin"], "abc");
        }
    }

    #[test]
    fn the_stub_harness_logs_its_calls_and_arguments() {
        let mut w = World::new(Format::V2).unwrap();
        w.apply(&Action::StubHarness(StubHarness {
            script: vec!["keep_args".into()],
            ..Default::default()
        }))
        .unwrap();
        let harness = w.root.join("harness/harness");
        let ok = Command::new(&harness)
            .args(["prompt.md", "x"])
            .current_dir(&w.clone)
            .status()
            .unwrap();
        assert!(ok.success());
        assert_eq!(w.harness_calls(), 1);
        assert_eq!(w.harness_argv(), ["prompt.md", "x"]);
    }

    #[test]
    fn a_plain_run_records_both_streams_and_the_code() {
        let w = World::new(Format::V2).unwrap();
        let mut inv = Invocation::new(&["-c", "echo out; echo err >&2; pwd; exit 3"]);
        inv.cwd = Some("seed".into());
        let out = w.run(Path::new("/bin/sh"), &inv).unwrap();
        assert_eq!(out.status, Status::Code(3));
        assert_eq!(out.stdout, format!("out\n{}\n", w.seed.display()).into_bytes());
        assert_eq!(out.stderr, b"err\n");
    }

    #[test]
    fn a_terminal_run_answers_questions_resizes_and_counts_frames() {
        let w = World::new(Format::V2).unwrap();
        let script = r#"trap 'stty size; exit 4' WINCH; printf '\033[?2026hone\033[?2026l\n'; printf 'Trust it? [y/N] '; read a; printf '\033[?2026hgot %s\033[?2026l\n' "$a"; while :; do sleep 0.02; done"#;
        let mut inv = Invocation::new(&["-c", script]);
        inv.tty = Some((100, 40));
        inv.answers = vec!["y".into()];
        inv.resize = vec![Resize {
            after_event: 2,
            cols: 80,
            rows: 24,
            touch: None,
        }];
        let out = w.run(Path::new("/bin/sh"), &inv).unwrap();
        assert_eq!(out.status, Status::Code(4));
        let text = String::from_utf8(out.pty.unwrap()).unwrap();
        assert_eq!(
            text,
            "\x1b[?2026hone\x1b[?2026l\r\nTrust it? [y/N] y\r\n\x1b[?2026hgot y\x1b[?2026l\r\n24 80\r\n"
        );
        assert_eq!(out.frames, 2);
        assert_eq!(out.resizes.len(), 1);
    }

    /// A child that holds until a resize's `touch` file exists sees the new
    /// size by then; an answer with `answer_after` waits for its question,
    /// however long the output is quiet before it.
    #[test]
    fn a_resize_touches_its_file_and_answers_wait_for_their_question() {
        let w = World::new(Format::V2).unwrap();
        let script = r#"printf '\033[?2026hheld\033[?2026l\n'; while [ ! -e ../resized ]; do sleep 0.02; done; stty size; sleep 0.6; printf 'Trust it? [y/N] '; read a; echo "got $a""#;
        let mut inv = Invocation::new(&["-c", script]);
        inv.tty = Some((100, 40));
        inv.answers = vec!["y".into()];
        inv.answer_after = Some("[y/N]".into());
        inv.resize = vec![Resize {
            after_event: 1,
            cols: 80,
            rows: 24,
            touch: Some("resized".into()),
        }];
        let out = w.run(Path::new("/bin/sh"), &inv).unwrap();
        assert_eq!(out.status, Status::Code(0));
        let text = String::from_utf8(out.pty.unwrap()).unwrap();
        assert_eq!(
            text,
            "\x1b[?2026hheld\x1b[?2026l\r\n24 80\r\nTrust it? [y/N] y\r\ngot y\r\n"
        );
        assert!(w.root.join("resized").exists());
        let mut plain = Invocation::new(&["-c", "true"]);
        plain.answer_after = Some("?".into());
        assert_eq!(
            w.run(Path::new("/bin/sh"), &plain).unwrap_err(),
            "answer_after needs tty"
        );
    }

    #[test]
    fn an_interrupt_after_some_output_reaches_the_binary() {
        let w = World::new(Format::V2).unwrap();
        let mut inv = Invocation::new(&[
            "-c",
            "trap 'echo caught; exit 130' INT; echo started; while :; do sleep 0.02; done",
        ]);
        inv.interrupt = Some(InterruptAfter {
            event: None,
            text: Some("started".into()),
            signal: "INT".into(),
            group: false,
        });
        let out = w.run(Path::new("/bin/sh"), &inv).unwrap();
        assert_eq!(out.status, Status::Code(130));
        assert_eq!(out.stdout, b"started\ncaught\n");
    }

    #[test]
    fn gh_keys_match_the_shell_pipeline() {
        assert_eq!(gh_key("Acme/Widget#12"), "acme-widget-12");
        assert_eq!(gh_key("a--b//c#1"), "a-b-c-1");
    }
}
