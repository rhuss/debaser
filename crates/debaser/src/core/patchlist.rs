//! The patch list `patches.json`, format v2 (port of `src/core/patchlist.ts`;
//! data-model.md "Patch list").
//!
//! Loading reads the file as a `serde_json::Value` and checks it by hand, so the
//! errors keep 0.1.2's wording (with the v2 key names). Saving writes the typed
//! structs, whose field order is the order of the file.

use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::core::errors::{Error, Result};
use crate::core::json::{js_number_string, require_version, write_json_atomic};
use crate::core::paths::Paths;
use crate::plugins::harness::registry as harness_registry;
use crate::plugins::sources::fork_branch::url_problem;

/// The `$schema` URL every saved patch list carries.
pub const SCHEMA_URL: &str = "https://ro14nd.de/debaser/schemas/patches-2.json";
/// The patch list format this debaser reads and writes.
pub const VERSION: u64 = 2;
/// The integration branch of a fresh patch list.
pub const DEFAULT_BRANCH: &str = "debaser";
/// The harness tasks that can have their own command.
pub const HARNESS_TASKS: [&str; 4] = ["conflict", "check", "acceptance", "rebase"];

#[cfg(feature = "schema")]
const EXAMPLE_ACCEPTANCE_RUN: [&str; 2] = ["{output}", "--version"];
#[cfg(feature = "schema")]
const EXAMPLE_HARNESS_COMMAND: [&str; 2] = ["claude", "-p"];

/// Where a patch comes from (data-model.md "Source"), tagged by `kind`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "kind")]
pub enum Source {
    /// An own branch of this repository.
    #[serde(rename = "branch")]
    Branch {
        /// The branch name.
        #[cfg_attr(feature = "schema", schemars(example = &"fix-jump-to-blocked"))]
        name: String,
    },
    /// A pull request on upstream or any other GitHub repository.
    #[serde(rename = "pr")]
    Pr {
        /// The repository the pull request is opened on, `owner/repo`.
        #[cfg_attr(feature = "schema", schemars(example = &"acme/widget"))]
        repo: String,
        /// The pull request number.
        #[cfg_attr(feature = "schema", schemars(range(min = 1), example = 109))]
        number: u64,
    },
    /// A branch of another repository, by `owner/repo` on GitHub or by any git URL
    /// (exactly one of `repo` and `url`).
    #[serde(rename = "fork-branch")]
    ForkBranch {
        /// The GitHub repository, `owner/repo`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "schema", schemars(example = &"other/widget"))]
        repo: Option<String>,
        /// Any git URL, without credentials.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "schema", schemars(example = &"https://git.example.org/x/widget.git"))]
        url: Option<String>,
        /// The branch in that repository.
        #[cfg_attr(feature = "schema", schemars(example = &"voice/dictation"))]
        branch: String,
    },
}

/// A check run against the built artifact after the build (spec 002).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct AcceptanceCheck {
    /// The command as an argument array; `{output}` stands for the artifact.
    #[cfg_attr(feature = "schema", schemars(length(min = 1), example = &EXAMPLE_ACCEPTANCE_RUN))]
    pub run: Vec<String>,
    /// The exit code the check expects (default 0).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(example = 0))]
    pub exit: Option<i64>,
    /// A regular expression the output must match.
    #[serde(default, rename = "match", skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(example = &"widget \\d+"))]
    pub r#match: Option<String>,
    /// Seconds after which the check fails.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(example = 60))]
    pub timeout: Option<f64>,
}

/// One patch in the merge order.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Patch {
    /// Where the patch comes from.
    #[cfg_attr(feature = "schema", schemars(example = examples::source()))]
    pub source: Source,
    /// One line that says what the patch does.
    #[cfg_attr(feature = "schema", schemars(example = &"Jump to the blocked task"))]
    pub description: String,
    /// The day the patch was added, `YYYY-MM-DD`.
    #[cfg_attr(feature = "schema", schemars(example = &"2026-11-04"))]
    pub added: String,
    /// A full commit SHA the patch is held at.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(
        feature = "schema",
        schemars(regex(pattern = r"^[0-9a-f]{40}$"), example = &"0123456789abcdef0123456789abcdef01234567")
    )]
    pub pin: Option<String>,
    /// A check of the built artifact for this patch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(example = examples::acceptance()))]
    pub acceptance: Option<AcceptanceCheck>,
}

/// A patch taken out of the merge order, kept for reference.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct RetiredPatch {
    /// The patch as it was.
    #[serde(flatten)]
    pub patch: Patch,
    /// The day it was retired, `YYYY-MM-DD`.
    #[cfg_attr(feature = "schema", schemars(example = &"2026-11-20"))]
    pub retired: String,
    /// Why it was retired.
    #[cfg_attr(feature = "schema", schemars(example = &"merged upstream"))]
    pub reason: String,
}

/// A harness command, and the adapter that reads its output.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct HarnessCommand {
    /// The command as an argument array; the prompt goes to its standard input.
    #[cfg_attr(feature = "schema", schemars(length(min = 1), example = &EXAMPLE_HARNESS_COMMAND))]
    pub command: Vec<String>,
    /// The adapter: `claude`, `codex`, `pi`, `opencode` or `plain`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(example = &"claude"))]
    pub kind: Option<String>,
}

/// Commands for single harness tasks, in place of the main one.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct HarnessTasks {
    /// Resolving a merge conflict.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(example = examples::harness_command()))]
    pub conflict: Option<HarnessCommand>,
    /// Fixing a failing step.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(example = examples::harness_command()))]
    pub check: Option<HarnessCommand>,
    /// Fixing a failing acceptance check.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(example = examples::harness_command()))]
    pub acceptance: Option<HarnessCommand>,
    /// Resolving a rebase conflict or check.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(example = examples::rebase_task()))]
    pub rebase: Option<HarnessCommand>,
}

impl HarnessTasks {
    /// The command for task `name`, when one is set.
    pub fn get(&self, name: &str) -> Option<&HarnessCommand> {
        match name {
            "conflict" => self.conflict.as_ref(),
            "check" => self.check.as_ref(),
            "acceptance" => self.acceptance.as_ref(),
            "rebase" => self.rebase.as_ref(),
            _ => None,
        }
    }

    fn set(&mut self, name: &str, command: HarnessCommand) {
        match name {
            "conflict" => self.conflict = Some(command),
            "check" => self.check = Some(command),
            "acceptance" => self.acceptance = Some(command),
            "rebase" => self.rebase = Some(command),
            _ => {}
        }
    }
}

/// The coding agent debaser asks to resolve conflicts and fix failures.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct HarnessConfig {
    /// The main command and adapter.
    #[serde(flatten)]
    pub command: HarnessCommand,
    /// Seconds after which a harness call is stopped.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(example = 900))]
    pub timeout_seconds: Option<f64>,
    /// How many harness calls a fix may take (at least 1).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(range(min = 1), example = 2))]
    pub attempts: Option<u64>,
    /// Commands for single tasks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(example = examples::tasks()))]
    pub tasks: Option<HarnessTasks>,
}

/// How the rebase phase treats own branches.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum RebaseMode {
    /// Rebase every own branch onto upstream.
    All,
    /// Rebase only branches that conflict with upstream.
    Conflicting,
    /// Never rebase.
    Off,
}

impl RebaseMode {
    /// Every mode, in the order messages list them.
    pub const ALL: [RebaseMode; 3] = [RebaseMode::All, RebaseMode::Conflicting, RebaseMode::Off];

    /// The mode as the patch list spells it.
    pub fn as_str(self) -> &'static str {
        match self {
            RebaseMode::All => "all",
            RebaseMode::Conflicting => "conflicting",
            RebaseMode::Off => "off",
        }
    }

    /// The mode named `s`.
    pub fn parse(s: &str) -> Option<RebaseMode> {
        RebaseMode::ALL.into_iter().find(|m| m.as_str() == s)
    }
}

/// The upstream repository the patches go on top of.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Upstream {
    /// The GitHub repository, `owner/repo`.
    #[cfg_attr(feature = "schema", schemars(regex(pattern = r"^[\w.-]+/[\w.-]+$"), example = &"acme/widget"))]
    pub repo: String,
    /// The git remote that fetches upstream (default `upstream`).
    #[cfg_attr(feature = "schema", schemars(example = &"upstream"))]
    pub remote: String,
    /// The upstream branch (default `main`).
    #[cfg_attr(feature = "schema", schemars(example = &"main"))]
    pub branch: String,
}

/// The patch list: what to build and how (data-model.md "Patch list").
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct PatchList {
    /// The schema of this file.
    #[serde(rename = "$schema", default = "schema_url")]
    #[cfg_attr(feature = "schema", schemars(example = &SCHEMA_URL))]
    pub schema: String,
    /// The format version, always 2.
    #[cfg_attr(feature = "schema", schemars(range(min = 2, max = 2), example = 2))]
    pub version: u64,
    /// The upstream repository.
    #[cfg_attr(feature = "schema", schemars(example = examples::upstream()))]
    pub upstream: Upstream,
    /// The integration branch debaser builds; it must differ from `upstream.branch`.
    #[cfg_attr(feature = "schema", schemars(example = &"debaser"))]
    pub branch: String,
    /// The built-in base recipe to use, overriding the automatic choice.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(example = &"bun-ts"))]
    pub base_recipe: Option<String>,
    /// Which own branches the rebase phase rebases.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(example = &"all"))]
    pub rebase: Option<RebaseMode>,
    /// The coding agent for conflicts and failures.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(example = examples::harness()))]
    pub harness: Option<HarnessConfig>,
    /// The build directory: absolute, or relative to the main worktree; kept as written.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(example = &"../widget-debaser"))]
    pub tree: Option<String>,
    /// The patches, in merge order.
    #[cfg_attr(feature = "schema", schemars(example = examples::patches()))]
    pub patches: Vec<Patch>,
    /// Patches taken out of the merge order.
    #[cfg_attr(feature = "schema", schemars(example = examples::retired()))]
    pub retired: Vec<RetiredPatch>,
}

/// Example values for the schema: every property has one, as in the recipe schema (SC-011).
#[cfg(feature = "schema")]
mod examples {
    use serde_json::{Value, json};

    pub fn source() -> Value {
        json!({ "kind": "pr", "repo": "acme/widget", "number": 109 })
    }
    pub fn acceptance() -> Value {
        json!({ "run": ["{output}", "--version"], "match": "widget \\d+" })
    }
    pub fn harness_command() -> Value {
        json!({ "command": ["claude", "-p"], "kind": "claude" })
    }
    pub fn rebase_task() -> Value {
        json!({ "command": ["pi", "-p"], "kind": "pi" })
    }
    pub fn tasks() -> Value {
        json!({ "rebase": rebase_task() })
    }
    pub fn upstream() -> Value {
        json!({ "repo": "acme/widget", "remote": "upstream", "branch": "main" })
    }
    pub fn harness() -> Value {
        json!({ "command": ["claude", "-p"], "kind": "claude", "attempts": 2, "tasks": tasks() })
    }
    pub fn patches() -> Value {
        json!([{ "source": source(), "description": "Jump to the blocked task", "added": "2026-11-04" }])
    }
    pub fn retired() -> Value {
        json!([{ "source": { "kind": "branch", "name": "old-fix" }, "description": "Old fix", "added": "2026-10-01",
                 "retired": "2026-11-20", "reason": "merged upstream" }])
    }
}

fn schema_url() -> String {
    SCHEMA_URL.to_string()
}

/// A fresh patch list (FR-001a).
pub fn create(upstream: Upstream) -> PatchList {
    PatchList {
        schema: SCHEMA_URL.to_string(),
        version: VERSION,
        upstream,
        branch: DEFAULT_BRANCH.to_string(),
        base_recipe: None,
        rebase: Some(RebaseMode::All),
        harness: None,
        tree: None,
        patches: Vec::new(),
        retired: Vec::new(),
    }
}

/// The patch list in `dir`, or `None` when there is none yet.
pub fn load(dir: &Path) -> Result<Option<PatchList>> {
    let path = Paths::new(dir).patch_list();
    let shown = path.display().to_string();
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(Error::msg(format!("{shown}: {e}"))),
    };
    let raw: Value = serde_json::from_str(&text).map_err(|e| Error::msg(format!("{shown}: {e}")))?;
    validate(&raw, &shown).map(Some)
}

/// Writes the patch list to `dir` (atomically), creating `dir` when needed.
pub fn save(dir: &Path, list: &PatchList) -> Result<()> {
    std::fs::create_dir_all(dir)?;
    write_json_atomic(&Paths::new(dir).patch_list(), list)
}

/// How a source is named in errors about its patch.
pub fn describe(s: &Source) -> String {
    match s {
        Source::Branch { name } => name.clone(),
        Source::Pr { repo, number } => format!("{repo}#{number}"),
        Source::ForkBranch { repo, url, branch } => {
            format!("{}:{branch}", repo.as_deref().or(url.as_deref()).unwrap_or("undefined"))
        }
    }
}

/// Validates a parsed patch list; `path` names the file in errors.
pub fn validate(raw: &Value, path: &str) -> Result<PatchList> {
    let Some(r) = raw.as_object() else {
        return Err(fail(format!("{path}: expected an object")));
    };
    require_version(raw, path, VERSION)?;
    let empty = Map::new();
    let up = object_or_empty(r.get("upstream"), &empty);
    let repo = match up.get("repo").and_then(text) {
        Some(repo) if is_repo_name(repo) => repo.to_string(),
        _ => return Err(fail(format!("{path}: upstream.repo must be owner/repo"))),
    };
    let upstream = Upstream {
        repo,
        remote: up.get("remote").and_then(text).unwrap_or("upstream").to_string(),
        branch: up.get("branch").and_then(text).unwrap_or("main").to_string(),
    };
    let branch = r.get("branch").and_then(text).unwrap_or(DEFAULT_BRANCH).to_string();
    let mut patches = Vec::new();
    if let Some(Value::Array(items)) = r.get("patches") {
        for (i, p) in items.iter().enumerate() {
            patches.push(patch(p, &format!("{path}: patches[{i}]"))?);
        }
    }
    let mut retired = Vec::new();
    if let Some(Value::Array(items)) = r.get("retired") {
        for (i, p) in items.iter().enumerate() {
            let x = object_or_empty(Some(p), &empty);
            retired.push(RetiredPatch {
                patch: patch(p, &format!("{path}: retired[{i}]"))?,
                retired: js_string_or_empty(x.get("retired")),
                reason: js_string_or_empty(x.get("reason")),
            });
        }
    }
    if branch == upstream.branch {
        return Err(fail(format!("{path}: branch must differ from upstream.branch")));
    }
    let mut list = PatchList {
        schema: SCHEMA_URL.to_string(),
        version: VERSION,
        upstream,
        branch,
        base_recipe: None,
        rebase: None,
        harness: None,
        tree: None,
        patches,
        retired,
    };
    if let Some(v) = r.get("base_recipe") {
        let Some(name) = text(v) else {
            return Err(fail(format!("{path}: base_recipe must name a base recipe")));
        };
        list.base_recipe = Some(name.to_string());
    }
    if let Some(v) = r.get("tree") {
        let Some(tree) = text(v) else {
            return Err(fail(format!(
                "{path}: tree must be a non-empty path to the build directory"
            )));
        };
        list.tree = Some(tree.to_string());
    }
    if let Some(v) = r.get("rebase") {
        let Some(mode) = v.as_str().and_then(RebaseMode::parse) else {
            let modes: Vec<&str> = RebaseMode::ALL.iter().map(|m| m.as_str()).collect();
            return Err(fail(format!("{path}: rebase must be one of {}", modes.join(", "))));
        };
        list.rebase = Some(mode);
    }
    if let Some(v) = r.get("harness") {
        list.harness = Some(harness(v, path)?);
    }
    Ok(list)
}

fn harness(v: &Value, path: &str) -> Result<HarnessConfig> {
    let empty = Map::new();
    let h = object_or_empty(Some(v), &empty);
    let positive = |name: &str| -> Result<Option<f64>> {
        match h.get(name) {
            None => Ok(None),
            Some(Value::Number(n)) if n.as_f64().is_some_and(|x| x > 0.0) => Ok(n.as_f64()),
            Some(_) => Err(fail(format!("{path}: harness.{name} must be a positive number"))),
        }
    };
    let command = harness_command(h, &format!("{path}: harness"))?;
    let timeout_seconds = positive("timeout_seconds")?;
    let attempts = positive("attempts")?;
    // Stored floored, so a fraction below 1 would become 0 attempts.
    if attempts.is_some_and(|a| a.floor() < 1.0) {
        return Err(fail(format!("{path}: harness.attempts must be at least 1")));
    }
    let mut config = HarnessConfig {
        command,
        timeout_seconds,
        attempts: attempts.map(|a| a.floor() as u64),
        tasks: None,
    };
    if let Some(t) = h.get("tasks") {
        let mut tasks = HarnessTasks::default();
        for (name, value) in js_entries(t) {
            if !HARNESS_TASKS.contains(&name.as_str()) {
                return Err(fail(format!(
                    "{path}: harness.tasks.{name} is not a task (conflict, check, acceptance, rebase)"
                )));
            }
            let task = object_or_empty(Some(value), &empty);
            tasks.set(&name, harness_command(task, &format!("{path}: harness.tasks.{name}"))?);
        }
        config.tasks = Some(tasks);
    }
    Ok(config)
}

fn harness_command(h: &Map<String, Value>, place: &str) -> Result<HarnessCommand> {
    let command = match h.get("command").and_then(strings) {
        Some(c) if !c.is_empty() => c,
        _ => {
            return Err(fail(format!("{place}.command must be a non-empty array of strings")));
        }
    };
    let kinds = harness_registry::names();
    let kind = match h.get("kind") {
        None => None,
        Some(Value::String(k)) if kinds.contains(&k.as_str()) => Some(k.clone()),
        Some(_) => return Err(fail(format!("{place}.kind must be one of {}", kinds.join(", ")))),
    };
    Ok(HarnessCommand { command, kind })
}

fn patch(value: &Value, place: &str) -> Result<Patch> {
    let empty = Map::new();
    let p = object_or_empty(Some(value), &empty);
    let description = match p.get("description") {
        Some(Value::String(d)) if !d.contains(['\r', '\n']) => d.clone(),
        _ => return Err(fail(format!("{place}: description must be a single line"))),
    };
    let s = source(p.get("source"), place)?;
    let pin = match p.get("pin") {
        None => None,
        Some(Value::String(pin)) if is_full_sha(pin) => Some(pin.clone()),
        Some(_) => return Err(fail(format!("{place}: pin must be a full commit SHA"))),
    };
    let acceptance = match p.get("acceptance") {
        None => None,
        Some(a) => Some(acceptance(a, &format!("{place} ({})", describe(&s)))?),
    };
    Ok(Patch {
        source: s,
        description,
        added: js_string_or_empty(p.get("added")),
        pin,
        acceptance,
    })
}

fn source(value: Option<&Value>, place: &str) -> Result<Source> {
    let empty = Map::new();
    let s = object_or_empty(value, &empty);
    let field = |name: &str| s.get(name).and_then(text);
    match s.get("kind").and_then(Value::as_str) {
        Some("branch") => {
            if let Some(name) = field("name") {
                return Ok(Source::Branch { name: name.into() });
            }
        }
        Some("pr") => {
            let number = s
                .get("number")
                .and_then(Value::as_f64)
                .filter(|n| n.fract() == 0.0 && *n > 0.0);
            if let (Some(repo), Some(number)) = (field("repo"), number) {
                return Ok(Source::Pr {
                    repo: repo.into(),
                    number: number as u64,
                });
            }
        }
        Some("fork-branch") => {
            if let Some(problem) = field("url").and_then(url_problem) {
                return Err(fail(format!("{place}: {problem}")));
            }
            if field("repo").is_some() && field("url").is_some() {
                return Err(fail(format!(
                    "{place}: a fork-branch source has exactly one of repo or url"
                )));
            }
            if let Some(branch) = field("branch") {
                if let Some(repo) = field("repo") {
                    return Ok(Source::ForkBranch {
                        repo: Some(repo.into()),
                        url: None,
                        branch: branch.into(),
                    });
                }
                if let Some(url) = field("url") {
                    return Ok(Source::ForkBranch {
                        repo: None,
                        url: Some(url.into()),
                        branch: branch.into(),
                    });
                }
            }
        }
        _ => {}
    }
    Err(fail(format!("{place}: invalid source")))
}

fn acceptance(value: &Value, place: &str) -> Result<AcceptanceCheck> {
    let empty = Map::new();
    let a = object_or_empty(Some(value), &empty);
    let run = match a.get("run").and_then(strings) {
        Some(run) if !run.is_empty() => run,
        _ => {
            return Err(fail(format!(
                "{place}: acceptance.run must be a non-empty array of strings"
            )));
        }
    };
    let exit = match a.get("exit") {
        None => None,
        Some(Value::Number(n)) if n.as_f64().is_some_and(|x| x.fract() == 0.0) => n.as_f64().map(|x| x as i64),
        Some(_) => return Err(fail(format!("{place}: acceptance.exit must be an integer"))),
    };
    let timeout = match a.get("timeout") {
        None => None,
        Some(Value::Number(n)) if n.as_f64().is_some_and(|x| x > 0.0) => n.as_f64(),
        Some(_) => return Err(fail(format!("{place}: acceptance.timeout must be a positive number"))),
    };
    let r#match = match a.get("match") {
        None => None,
        Some(Value::String(m)) => {
            if let Err(e) = regex_lite::Regex::new(m) {
                return Err(fail(format!(
                    "{place}: acceptance.match is not a valid regular expression: {}",
                    first_line(&e.to_string())
                )));
            }
            Some(m.clone())
        }
        Some(_) => return Err(fail(format!("{place}: acceptance.match must be a string"))),
    };
    Ok(AcceptanceCheck {
        run,
        exit,
        r#match,
        timeout,
    })
}

/// A precondition error with no explaining lines (0.1.2's `Explained`).
fn fail(message: String) -> Error {
    Error::explained(message, Vec::new())
}

/// A non-empty string (TypeScript `text`).
fn text(v: &Value) -> Option<&str> {
    v.as_str().filter(|s| !s.is_empty())
}

/// An array of strings (TypeScript `strings`).
fn strings(v: &Value) -> Option<Vec<String>> {
    v.as_array()?.iter().map(|x| x.as_str().map(String::from)).collect()
}

/// `(value ?? {}) as Record<string, unknown>`: an object's fields, or none.
fn object_or_empty<'a>(v: Option<&'a Value>, empty: &'a Map<String, Value>) -> &'a Map<String, Value> {
    v.and_then(Value::as_object).unwrap_or(empty)
}

/// `Object.entries((v ?? {}))` for the values JSON can hold.
fn js_entries(v: &Value) -> Vec<(String, &Value)> {
    match v {
        Value::Object(m) => m.iter().map(|(k, v)| (k.clone(), v)).collect(),
        Value::Array(a) => a.iter().enumerate().map(|(i, v)| (i.to_string(), v)).collect(),
        Value::String(s) if !s.is_empty() => vec![("0".into(), &Value::Null)],
        _ => Vec::new(),
    }
}

/// `owner/repo` with the characters of `[\w.-]` on both sides.
pub fn is_repo_name(s: &str) -> bool {
    let ok = |part: &str| {
        !part.is_empty()
            && part
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'))
    };
    matches!(s.split_once('/'), Some((owner, name)) if ok(owner) && ok(name))
}

/// A full, lowercase commit SHA.
pub fn is_full_sha(s: &str) -> bool {
    s.len() == 40 && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// `String(v)` for a JSON value.
fn js_string(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => number_text(n),
        Value::Bool(b) => b.to_string(),
        Value::Null => "null".into(),
        Value::Array(a) => a
            .iter()
            .map(|x| if x.is_null() { String::new() } else { js_string(x) })
            .collect::<Vec<_>>()
            .join(","),
        Value::Object(_) => "[object Object]".into(),
    }
}

/// `String(v ?? "")`.
fn js_string_or_empty(v: Option<&Value>) -> String {
    match v {
        None | Some(Value::Null) => String::new(),
        Some(v) => js_string(v),
    }
}

fn number_text(n: &serde_json::Number) -> String {
    n.as_i64()
        .map(|i| i.to_string())
        .or_else(|| n.as_u64().map(|u| u.to_string()))
        .unwrap_or_else(|| js_number_string(n.as_f64().unwrap_or(f64::NAN)))
}

fn first_line(s: &str) -> &str {
    s.lines().next().unwrap_or(s)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::path::PathBuf;

    /// A fresh scratch directory, removed when dropped.
    struct Scratch(PathBuf);
    impl Scratch {
        fn new(tag: &str) -> Scratch {
            use std::sync::atomic::{AtomicUsize, Ordering};
            static N: AtomicUsize = AtomicUsize::new(0);
            let p = std::env::temp_dir().join(format!(
                "debaser-patchlist-{tag}-{}-{}",
                std::process::id(),
                N.fetch_add(1, Ordering::SeqCst)
            ));
            let _ = std::fs::remove_dir_all(&p);
            std::fs::create_dir_all(&p).unwrap();
            Scratch(p)
        }
        fn file(&self) -> PathBuf {
            self.0.join("patches.json")
        }
        fn write(&self, v: &Value) {
            std::fs::write(self.file(), v.to_string()).unwrap();
        }
    }
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn up() -> Value {
        json!({ "repo": "acme/widget", "branch": "main" })
    }

    fn widget() -> Upstream {
        Upstream {
            repo: "acme/widget".into(),
            remote: "upstream".into(),
            branch: "main".into(),
        }
    }

    fn err(dir: &Path) -> String {
        load(dir).unwrap_err().to_string()
    }

    #[test]
    fn a_missing_config_has_defaults_a_saved_one_reads_back_the_same() {
        let s = Scratch::new("roundtrip");
        let dir = s.0.join("not-yet");
        assert!(load(&dir).unwrap().is_none());
        let mut saved = create(widget());
        saved.patches = vec![
            Patch {
                source: Source::Pr {
                    repo: "acme/widget".into(),
                    number: 109,
                },
                description: "Jump".into(),
                added: "2026-11-04".into(),
                pin: None,
                acceptance: None,
            },
            Patch {
                source: Source::Branch { name: "mine".into() },
                description: "Mine".into(),
                added: "2026-11-04".into(),
                pin: Some("a".repeat(40)),
                acceptance: Some(AcceptanceCheck {
                    run: vec!["{output}".into(), "--version".into()],
                    exit: Some(0),
                    r#match: Some("widget \\d+".into()),
                    timeout: None,
                }),
            },
        ];
        saved.retired = vec![RetiredPatch {
            patch: Patch {
                source: Source::Branch { name: "old".into() },
                description: "Old".into(),
                added: "2026-10-01".into(),
                pin: None,
                acceptance: None,
            },
            retired: "2026-11-04".into(),
            reason: "merged".into(),
        }];
        saved.harness = Some(HarnessConfig {
            command: HarnessCommand {
                command: vec!["claude".into(), "-p".into()],
                kind: Some("claude".into()),
            },
            timeout_seconds: None,
            attempts: Some(2),
            tasks: Some(HarnessTasks {
                rebase: Some(HarnessCommand {
                    command: vec!["pi".into()],
                    kind: Some("pi".into()),
                }),
                ..HarnessTasks::default()
            }),
        });
        save(&dir, &saved).unwrap();
        let text = std::fs::read_to_string(dir.join("patches.json")).unwrap();
        assert!(text.ends_with("}\n"));
        assert!(text.starts_with(&format!("{{\n  \"$schema\": \"{SCHEMA_URL}\",\n  \"version\": 2,\n")));
        assert_eq!(load(&dir).unwrap().unwrap(), saved);
    }

    #[test]
    fn a_config_from_a_newer_tool_or_with_a_broken_harness_is_refused() {
        let s = Scratch::new("refused");
        s.write(&json!({ "version": 3, "upstream": up() }));
        assert!(err(&s.0).contains("version 3 is newer than this debaser understands (2); upgrade debaser"));
        s.write(&json!({ "version": 2, "upstream": up(), "harness": { "command": [] } }));
        assert!(err(&s.0).ends_with("patches.json: harness.command must be a non-empty array of strings"));
        s.write(&json!({ "version": 2, "upstream": up(), "harness": { "command": "claude" } }));
        assert!(err(&s.0).contains("harness.command"));
        s.write(&json!({ "version": 2, "upstream": up(), "rebase": "sometimes" }));
        assert!(err(&s.0).contains("rebase must be one of all, conflicting, off"));
        std::fs::write(s.file(), "{ not json").unwrap();
        assert!(err(&s.0).contains(&s.file().display().to_string()));
    }

    #[test]
    fn harness_attempts_must_floor_to_at_least_1() {
        let s = Scratch::new("attempts");
        let write = |attempts: f64| {
            s.write(&json!({ "version": 2, "upstream": up(), "harness": { "command": ["h"], "attempts": attempts } }))
        };
        write(0.5);
        assert!(err(&s.0).contains("harness.attempts must be at least 1"));
        for attempts in [0.0, -1.0] {
            write(attempts);
            assert!(err(&s.0).contains("harness.attempts must be a positive number"));
        }
        write(1.0);
        assert_eq!(load(&s.0).unwrap().unwrap().harness.unwrap().attempts, Some(1));
        write(2.7);
        assert_eq!(load(&s.0).unwrap().unwrap().harness.unwrap().attempts, Some(2));
    }

    #[test]
    fn harness_kind_must_be_one_of_the_registered_adapters() {
        let s = Scratch::new("kind");
        s.write(&json!({ "version": 2, "upstream": up(), "harness": { "command": ["h"], "kind": "gpt" } }));
        assert!(err(&s.0).contains("harness.kind must be one of claude, codex, pi, opencode, plain"));
        for kind in ["claude", "codex", "pi", "opencode", "plain"] {
            s.write(&json!({ "version": 2, "upstream": up(), "harness": { "command": ["h"], "kind": kind } }));
            assert_eq!(
                load(&s.0).unwrap().unwrap().harness.unwrap().command.kind.as_deref(),
                Some(kind)
            );
        }
    }

    #[test]
    fn fork_branch_sources_have_exactly_one_of_repo_or_url_without_credentials() {
        let s = Scratch::new("fork");
        let one = |source: Value| {
            s.write(&json!({
                "version": 2, "upstream": up(),
                "patches": [{ "source": source, "description": "x", "added": "" }]
            }))
        };
        one(json!({ "kind": "fork-branch", "repo": "a/b", "url": "https://x/y.git", "branch": "b" }));
        assert!(err(&s.0).contains("exactly one of repo or url"));
        one(json!({ "kind": "fork-branch", "url": "https://user:secret@x.org/y.git", "branch": "b" }));
        assert!(err(&s.0).contains("carries credentials"));
        one(json!({ "kind": "fork-branch", "url": "https://x.org/y.git", "branch": "b" }));
        assert_eq!(
            load(&s.0).unwrap().unwrap().patches[0].source,
            Source::ForkBranch {
                repo: None,
                url: Some("https://x.org/y.git".into()),
                branch: "b".into()
            }
        );
    }

    #[test]
    fn the_build_directory_tree_reads_back_as_written_an_empty_one_is_refused() {
        let s = Scratch::new("tree");
        let base = create(widget());
        for tree in ["../widget-debaser", "/abs/elsewhere", "."] {
            let mut list = base.clone();
            list.tree = Some(tree.into());
            save(&s.0, &list).unwrap();
            assert_eq!(load(&s.0).unwrap().unwrap().tree.as_deref(), Some(tree));
            let raw: Value = serde_json::from_str(&std::fs::read_to_string(s.file()).unwrap()).unwrap();
            assert_eq!(raw["tree"], json!(tree));
        }
        save(&s.0, &base).unwrap();
        assert_eq!(load(&s.0).unwrap().unwrap().tree, None);
        let mut raw = serde_json::to_value(&base).unwrap();
        raw["tree"] = json!("");
        s.write(&raw);
        assert!(err(&s.0).ends_with("patches.json: tree must be a non-empty path to the build directory"));
    }

    #[test]
    fn a_patch_list_without_version_2_is_refused() {
        let s = Scratch::new("version");
        s.write(&json!({ "version": 1, "upstream": up() }));
        assert!(err(&s.0).ends_with("patches.json: expected version 2, found 1"));
        s.write(&json!({ "upstream": up() }));
        assert!(err(&s.0).ends_with("patches.json: expected version 2, found none"));
    }

    #[test]
    fn validation_messages_use_the_v2_key_names() {
        let s = Scratch::new("names");
        s.write(&json!({ "version": 2, "upstream": { "repo": "widget" } }));
        assert!(err(&s.0).ends_with(": upstream.repo must be owner/repo"));
        s.write(&json!({ "version": 2, "upstream": up(), "branch": "main" }));
        assert!(err(&s.0).ends_with(": branch must differ from upstream.branch"));
        s.write(&json!({ "version": 2, "upstream": up(), "base_recipe": "" }));
        assert!(err(&s.0).ends_with(": base_recipe must name a base recipe"));
        s.write(&json!({ "version": 2, "upstream": up(), "harness": { "command": ["h"], "timeout_seconds": 0 } }));
        assert!(err(&s.0).ends_with(": harness.timeout_seconds must be a positive number"));
        s.write(&json!({ "version": 2, "upstream": up(), "harness": { "command": ["h"], "tasks": { "review": {} } } }));
        assert!(err(&s.0).ends_with(": harness.tasks.review is not a task (conflict, check, acceptance, rebase)"));
        s.write(&json!({ "version": 2, "upstream": up(),
            "patches": [{ "source": { "kind": "branch", "name": "x" }, "description": "x", "added": "",
                          "acceptance": { "run": ["t"], "exit": 1.5 } }] }));
        assert!(err(&s.0).ends_with(": patches[0] (x): acceptance.exit must be an integer"));
        s.write(&json!({ "version": 2, "upstream": up(),
            "patches": [{ "source": { "kind": "pr", "repo": "a/b", "number": 0 }, "description": "x", "added": "" }] }));
        assert!(err(&s.0).ends_with(": patches[0]: invalid source"));
    }
}

#[cfg(all(test, feature = "schema"))]
mod schema_tests {
    #[test]
    fn every_patch_list_key_has_a_description_and_an_example() {
        let schema = serde_json::to_value(schemars::schema_for!(super::PatchList)).unwrap();
        assert_eq!(
            crate::recipes::format::schema_tests::undocumented(&schema),
            Vec::<String>::new()
        );
    }
}
