//! The patch list `patches.json`, format v2 (port of `src/core/patchlist.ts`;
//! data-model.md "Patch list").
//!
//! Loading reads the file as a `serde_json::Value` and checks it by hand, so the
//! errors keep 0.1.2's wording (with the v2 key names). Saving writes the typed
//! structs, whose field order is the order of the file.

use std::borrow::Cow;
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::core::duration::{self, Timeout};

/// How many harness calls a fix may take when the patch list sets none.
pub const DEFAULT_ATTEMPTS: u64 = 3;
/// The most attempts the runner can count.
pub const MAX_ATTEMPTS: u32 = u32::MAX;
use crate::core::errors::{Error, Result};
use crate::core::json::{js_number_string, require_version, to_value, write_atomic, write_json_atomic};
use crate::core::json_edit::{self, Item};
use crate::core::paths::Paths;
use crate::core::text::visible;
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

/// A branch in the operator's fork used for an external pull request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct Substitution {
    /// The branch that supplies this patch's commits.
    #[cfg_attr(feature = "schema", schemars(example = &"rebase/widget-109"))]
    pub branch: String,
    /// The credential-free destination that origin pushes to.
    #[cfg_attr(feature = "schema", schemars(example = &"https://github.com/me/widget.git"))]
    pub fork: String,
    /// The original PR head when the substitute was created.
    #[cfg_attr(feature = "schema", schemars(regex(pattern = r"^[0-9a-f]{40}$"), example = &"0123456789abcdef0123456789abcdef01234567"))]
    pub original_head: String,
    /// The configured upstream commit fetched when the substitute was created.
    #[cfg_attr(feature = "schema", schemars(regex(pattern = r"^[0-9a-f]{40}$"), example = &"fedcba9876543210fedcba9876543210fedcba9876"))]
    pub original_upstream: String,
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
    /// Use a branch on the recorded fork while retaining the PR as the patch identity.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(example = examples::substitution()))]
    pub substitution: Option<Substitution>,
}

impl Patch {
    /// The branch in the operator's fork this patch is built from: an own
    /// branch, or the substitute of a pull request.
    pub fn own_branch(&self) -> Option<&str> {
        match (&self.substitution, &self.source) {
            (Some(copy), _) => Some(&copy.branch),
            (None, Source::Branch { name }) => Some(name),
            _ => None,
        }
    }

    pub fn effective_source(&self) -> Cow<'_, Source> {
        match &self.substitution {
            Some(copy) => Cow::Owned(Source::Branch {
                name: copy.branch.clone(),
            }),
            None => Cow::Borrowed(&self.source),
        }
    }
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
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct HarnessCommand {
    /// The command as an argument array, replacing the kind's built-in call;
    /// the prompt goes to a file named by `{prompt_file}` and by
    /// `DEBASER_PROMPT` (standard input is closed).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(
        feature = "schema",
        schemars(length(min = 1), example = &EXAMPLE_HARNESS_COMMAND)
    )]
    pub command: Option<Vec<String>>,
    /// The adapter and profile: `claude`, `codex`, `pi`, `opencode` or `plain`.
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
    /// Whether no task names its own agent.
    pub fn is_empty(&self) -> bool {
        [&self.conflict, &self.check, &self.acceptance, &self.rebase]
            .iter()
            .all(|task| task.is_none())
    }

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
    /// How long a harness call may run: a duration such as `15m`, or whole seconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(example = &"15m"))]
    pub timeout: Option<Timeout>,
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
    /// The commit builds start from instead of the branch tip; absent: follow the branch head.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(example = examples::pin()))]
    pub pin: Option<UpstreamPin>,
}

/// A pinned upstream commit (spec 014): what builds, and the tag it came from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct UpstreamPin {
    /// The full commit SHA builds start from.
    #[cfg_attr(
        feature = "schema",
        schemars(regex(pattern = r"^[0-9a-f]{40}$"), example = &"3f2a1b0c0d9e8f7a6b5c4d3e2f1a0b9c8d7e6f5a")
    )]
    pub commit: String,
    /// The tag the pin came from; absent for a commit pin.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(example = &"v1.2.3"))]
    pub tag: Option<String>,
}

impl UpstreamPin {
    /// The first seven characters of the commit.
    pub fn short(&self) -> &str {
        &self.commit[..self.commit.len().min(7)]
    }

    /// How messages name the pin: `<tag> (<short>)`, or the short commit
    /// alone. The tag can come from outside (a shared file), so it is shown
    /// made visible: no escape sequence in it can redraw the line.
    pub fn named(&self) -> String {
        match &self.tag {
            Some(tag) => format!("{} ({})", visible(tag), self.short()),
            None => self.short().to_string(),
        }
    }
}

/// Where builds are published (spec 009): a branch that only ever moves by
/// fast-forward, distinct from the upstream branch and the integration branch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct PublishTarget {
    /// The git remote to push publish commits to (default `origin`); written only when set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(example = &"downstream"))]
    pub remote: Option<String>,
    /// The branch on that remote that receives publish commits.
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
    /// Where `build --publish` and `debaser publish` publish builds; absent: no publishing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(example = examples::publish()))]
    pub publish: Option<PublishTarget>,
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
    pub fn substitution() -> Value {
        json!({
            "branch": "rebase/widget-109",
            "fork": "https://github.com/me/widget.git",
            "originalHead": "0123456789abcdef0123456789abcdef01234567",
            "originalUpstream": "fedcba9876543210fedcba9876543210fedcba9876"
        })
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
    pub fn pin() -> Value {
        json!({ "commit": "3f2a1b0c0d9e8f7a6b5c4d3e2f1a0b9c8d7e6f5a", "tag": "v1.2.3" })
    }
    pub fn harness() -> Value {
        json!({ "command": ["claude", "-p"], "kind": "claude", "attempts": 2, "tasks": tasks() })
    }
    pub fn publish() -> Value {
        json!({ "remote": "downstream", "branch": "main" })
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
        publish: None,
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

/// Changes the text of the patch list in `dir` with `change` (atomically),
/// when the result still loads.
pub fn edit(dir: &Path, change: impl FnOnce(&str) -> Result<String>) -> Result<()> {
    let path = Paths::new(dir).patch_list();
    let shown = path.display().to_string();
    let text = std::fs::read_to_string(&path).map_err(|e| Error::msg(format!("{shown}: {e}")))?;
    let changed = change(&text)?;
    let raw: Value = serde_json::from_str(&changed).map_err(|e| Error::msg(format!("{shown}: {e}")))?;
    validate(&raw, &shown)?;
    write_atomic(&path, changed.as_bytes())
}

fn no_object() -> Error {
    Error::msg("the patch list is not a JSON object")
}

/// Records `tree` as the build directory in the patch list in `dir`, and
/// changes nothing else in the file (issue #28).
pub fn save_tree(dir: &Path, tree: &str) -> Result<()> {
    edit(dir, |text| {
        json_edit::set(text, &["tree"], &tree.into(), field_order).ok_or_else(no_object)
    })
}

/// Records `pin` as the upstream pin in the patch list in `dir`, or none, and
/// changes nothing else in the file: in a pin that is there, only its commit
/// and its tag (issue #28).
pub fn save_pin(dir: &Path, pin: Option<&UpstreamPin>) -> Result<()> {
    const PIN: [&str; 2] = ["upstream", "pin"];
    const COMMIT: [&str; 3] = ["upstream", "pin", "commit"];
    const TAG: [&str; 3] = ["upstream", "pin", "tag"];
    edit(dir, |text| {
        let Some(pin) = pin else {
            return json_edit::remove(text, &PIN).ok_or_else(no_object);
        };
        let raw: Value = serde_json::from_str(text).map_err(|e| Error::msg(e.to_string()))?;
        if !raw["upstream"]["pin"].is_object() {
            return json_edit::set(text, &PIN, &to_value(pin), field_order).ok_or_else(no_object);
        }
        let text = json_edit::set(text, &COMMIT, &pin.commit.as_str().into(), field_order).ok_or_else(no_object)?;
        match &pin.tag {
            Some(tag) => json_edit::set(&text, &TAG, &tag.as_str().into(), field_order),
            None => json_edit::remove(&text, &TAG),
        }
        .ok_or_else(no_object)
    })
}

/// [`edit`] for a change of the live patches at their places in `patches`, which
/// must still be the ones in the file: someone may have edited it since it was
/// read, while the command asked a question, say.
fn edit_patches(dir: &Path, patches: &[Patch], change: impl FnOnce(&str) -> Option<String>) -> Result<()> {
    edit(dir, |text| {
        let shown = Paths::new(dir).patch_list().display().to_string();
        let raw: Value = serde_json::from_str(text).map_err(|e| Error::msg(format!("{shown}: {e}")))?;
        if validate(&raw, &shown)?.patches != patches {
            return Err(Error::msg(format!(
                "{shown} was changed in the meantime; nothing was saved, run the command again"
            )));
        }
        change(text).ok_or_else(no_object)
    })
}

/// Adds `patch` to the patch list in `dir` as the live patch at the 0-based
/// place `at`, `patches` being the ones before; the rest of the file stays as
/// it was written (issue #28).
pub fn save_added(dir: &Path, patches: &[Patch], patch: &Patch, at: usize) -> Result<()> {
    edit_patches(dir, patches, |text| {
        json_edit::insert_item(text, "patches", at, &Item::Value(&to_value(patch)), field_order)
    })
}

/// The keys of a patch's entry in the order [`save`] writes them.
const ENTRY: &[&str] = &[
    "source",
    "description",
    "added",
    "pin",
    "acceptance",
    "substitution",
    "retired",
    "reason",
];

/// Records `copy` as the substitute of the live patch at the 0-based place `at`
/// of `patches`, or none; the rest of its entry and of the file stays as it was
/// written (issue #28).
pub fn save_substitution(dir: &Path, patches: &[Patch], at: usize, copy: Option<&Substitution>) -> Result<()> {
    edit_patches(dir, patches, |text| {
        let entry = *json_edit::items(text, "patches").get(at)?;
        let entry = match copy {
            Some(copy) => json_edit::set(entry, &["substitution"], &to_value(copy), |_| ENTRY)?,
            None => json_edit::remove(entry, &["substitution"])?,
        };
        json_edit::replace_item(text, "patches", at, &entry)
    })
}

/// Moves the live patch at the 0-based place `at` of `patches` to the end of
/// the retired ones, as `retired`. Its entry keeps its text and gets the day
/// and the reason; the rest of the file stays as it was written (issue #28).
pub fn save_retired(dir: &Path, patches: &[Patch], at: usize, retired: &RetiredPatch) -> Result<()> {
    edit_patches(dir, patches, |text| {
        let entry = *json_edit::items(text, "patches").get(at)?;
        let entry = json_edit::set(entry, &["retired"], &retired.retired.as_str().into(), |_| ENTRY)?;
        let entry = json_edit::set(&entry, &["reason"], &retired.reason.as_str().into(), |_| ENTRY)?;
        let text = json_edit::remove_item(text, "patches", at)?;
        let end = json_edit::items(&text, "retired").len();
        json_edit::insert_item(&text, "retired", end, &Item::Text(&entry), field_order)
    })
}

/// Puts the live `patches` of the patch list in `dir` in the order of
/// `ordered`, which holds the same ones. Every entry keeps its text, and the
/// rest of the file stays as it was written (issue #28).
pub fn save_order(dir: &Path, patches: &[Patch], ordered: &[Patch]) -> Result<()> {
    let mut left: Vec<usize> = (0..patches.len()).collect();
    let order: Vec<usize> = ordered
        .iter()
        .filter_map(|patch| {
            let i = left.iter().position(|i| patches[*i] == *patch)?;
            Some(left.remove(i))
        })
        .collect();
    edit_patches(dir, patches, |text| json_edit::reorder_items(text, "patches", &order))
}

/// The keys of the object at `path` in the order [`save`] writes them.
pub fn field_order(path: &[&str]) -> &'static [&'static str] {
    match path {
        [] => &[
            "$schema",
            "version",
            "upstream",
            "branch",
            "base_recipe",
            "rebase",
            "harness",
            "tree",
            "publish",
            "patches",
            "retired",
        ],
        ["upstream"] => &["repo", "remote", "branch", "pin"],
        ["upstream", "pin"] => &["commit", "tag"],
        ["harness"] => &["command", "kind", "timeout", "attempts", "tasks"],
        ["harness", "tasks"] => &HARNESS_TASKS,
        ["harness", "tasks", _] => &["command", "kind"],
        ["publish"] => &["remote", "branch"],
        _ => &[],
    }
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
    let pin = match up.get("pin") {
        None | Some(Value::Null) => None,
        Some(v) => Some(upstream_pin(v, path)?),
    };
    let upstream = Upstream {
        repo,
        remote: up.get("remote").and_then(text).unwrap_or("upstream").to_string(),
        branch: up.get("branch").and_then(text).unwrap_or("main").to_string(),
        pin,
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
        publish: None,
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
    if let Some(v) = r.get("publish") {
        list.publish = Some(publish(v, path)?);
    }
    Ok(list)
}

/// `upstream.pin`: a full commit and an optional tag without whitespace.
fn upstream_pin(v: &Value, path: &str) -> Result<UpstreamPin> {
    let Some(p) = v.as_object() else {
        return Err(fail(format!(
            "{path}: upstream.pin must be an object with a commit and an optional tag"
        )));
    };
    let commit = match p.get("commit").and_then(Value::as_str) {
        Some(c) if is_full_sha(c) => c.to_string(),
        _ => return Err(fail(format!("{path}: upstream.pin.commit must be a full commit SHA"))),
    };
    let tag = match p.get("tag") {
        None | Some(Value::Null) => None,
        Some(Value::String(t)) if is_tag_name(t) => Some(t.clone()),
        Some(_) => return Err(fail(format!("{path}: upstream.pin.tag must be a tag name"))),
    };
    Ok(UpstreamPin { commit, tag })
}

/// A non-empty tag name without whitespace or control characters.
pub fn is_tag_name(name: &str) -> bool {
    !name.is_empty() && !name.chars().any(|c| c.is_whitespace() || c.is_control())
}

/// The publish target's shape only: whether it names upstream or the
/// integration branch is refused before a command changes anything, so `list`
/// and `status` still show it (FR-002).
fn publish(v: &Value, path: &str) -> Result<PublishTarget> {
    let Some(p) = v.as_object() else {
        return Err(fail(format!(
            "{path}: publish must be an object with a branch and an optional remote"
        )));
    };
    let branch = match p.get("branch").and_then(Value::as_str) {
        Some(b) if is_branch_name(b) => b.to_string(),
        _ => return Err(fail(format!("{path}: publish.branch must be a valid branch name"))),
    };
    let remote = match p.get("remote") {
        None => None,
        Some(Value::String(r)) if is_remote_name(r) => Some(r.clone()),
        Some(_) => return Err(fail(format!("{path}: publish.remote must be the name of a git remote"))),
    };
    Ok(PublishTarget { remote, branch })
}

/// A remote's name, as git accepts one: `refs/remotes/<name>/<branch>` is a
/// valid ref (no leading `/`, no `..`, ...), and never read as an option or a
/// URL (no leading `-`, no whitespace or `:`).
pub(crate) fn is_remote_name(name: &str) -> bool {
    !name.chars().any(char::is_whitespace) && is_branch_name(&format!("{name}/x"))
}

/// A name `git check-ref-format --branch` accepts, checked without git:
/// `refs/heads/<name>` is a valid ref and the name does not start with `-`.
///
/// Not a second validator beside `git::valid_branch_name`, which asks git and
/// decides wherever a command names or creates a branch: [`validate`] is a
/// pure function of the patch list's JSON that every command runs on load, so
/// it checks the publish target's shape without starting git. It is used for
/// that shape only.
pub(crate) fn is_branch_name(name: &str) -> bool {
    if name.is_empty()
        || name.starts_with('-')
        || name == "@"
        || name == "HEAD"
        || name.contains("@{")
        || name.contains("..")
    {
        return false;
    }
    if name.ends_with('/') || name.ends_with('.') || name.starts_with('/') || name.contains("//") {
        return false;
    }
    let bad_char = |c: char| c.is_ascii_control() || matches!(c, ' ' | '~' | '^' | ':' | '?' | '*' | '[' | '\\');
    if name.chars().any(bad_char) {
        return false;
    }
    name.split('/')
        .all(|part| !part.is_empty() && !part.starts_with('.') && !part.ends_with(".lock"))
}

fn harness(v: &Value, path: &str) -> Result<HarnessConfig> {
    // A present harness must be an object: `null`, `[]` or a bare string is a
    // mistake, not "no agent".
    let Some(h) = v.as_object() else {
        return Err(fail(format!("{path}: harness must be an object")));
    };
    // The old key is refused by name, so the rename is never silent (FR-017).
    if h.contains_key("timeout_seconds") {
        return Err(fail(format!("{path}: harness.timeout_seconds is now harness.timeout")));
    }
    let positive = |name: &str| -> Result<Option<f64>> {
        match h.get(name) {
            None => Ok(None),
            Some(Value::Number(n)) if n.as_f64().is_some_and(|x| x > 0.0) => Ok(n.as_f64()),
            Some(_) => Err(fail(format!("{path}: harness.{name} must be a positive number"))),
        }
    };
    // The top level may carry no agent at all: its limits still apply.
    let command = harness_command(h, &format!("{path}: harness"), true)?;
    let timeout = match h.get("timeout") {
        None => None,
        Some(value) => {
            Some(duration::from_json(value).map_err(|reason| fail(format!("{path}: harness.timeout {reason}")))?)
        }
    };
    let attempts = positive("attempts")?;
    // Stored floored, so a fraction below 1 would become 0 attempts.
    if attempts.is_some_and(|a| a.floor() < 1.0) {
        return Err(fail(format!("{path}: harness.attempts must be at least 1")));
    }
    // The runner counts attempts in 32 bits; a larger count would wrap to 0.
    if attempts.is_some_and(|a| a.floor() > f64::from(MAX_ATTEMPTS)) {
        return Err(fail(format!("{path}: harness.attempts must be at most {MAX_ATTEMPTS}")));
    }
    let mut config = HarnessConfig {
        command,
        timeout,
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
            let place = format!("{path}: harness.tasks.{name}");
            let Some(task) = value.as_object() else {
                return Err(fail(format!("{place} must be an object")));
            };
            // A literal empty entry sets neither kind nor command, so it
            // counts as none and is skipped (spec 015, settings table).
            if task.is_empty() {
                continue;
            }
            // Limits are top level only; a task names a kind or a command.
            for key in task.keys() {
                if key != "kind" && key != "command" {
                    return Err(fail(format!("{place}.{key} is not a task setting (kind, command)")));
                }
            }
            tasks.set(&name, harness_command(task, &place, false)?);
        }
        if !tasks.is_empty() {
            config.tasks = Some(tasks);
        }
    }
    Ok(config)
}

/// A command and adapter. `allow_empty` is true for the top level, which may
/// have no agent; a task must always name one.
fn harness_command(h: &Map<String, Value>, place: &str, allow_empty: bool) -> Result<HarnessCommand> {
    let command = match h.get("command") {
        None => None,
        Some(v) => match strings(v) {
            // The program must be named; later arguments may be empty strings.
            Some(c) if c.first().is_some_and(|program| !program.is_empty()) => Some(c),
            _ => {
                return Err(fail(format!("{place}.command must be a non-empty array of strings")));
            }
        },
    };
    let kinds = harness_registry::names();
    let kind = match h.get("kind") {
        None => None,
        Some(Value::String(k)) if kinds.contains(&k.as_str()) => Some(k.clone()),
        Some(_) => return Err(fail(format!("{place}.kind must be one of {}", kinds.join(", ")))),
    };
    match (&kind, &command) {
        (None, None) if !allow_empty => {
            return Err(fail(format!("{place} must name a kind or a command")));
        }
        (Some(k), None) if k == "plain" => {
            return Err(fail(format!("{place}.command is required when kind is plain")));
        }
        _ => {}
    }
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
        None | Some(Value::Null) => None,
        Some(Value::String(pin)) if is_full_sha(pin) => Some(pin.clone()),
        Some(_) => return Err(fail(format!("{place}: pin must be a full commit SHA"))),
    };
    let acceptance = match p.get("acceptance") {
        None => None,
        Some(a) => Some(acceptance(a, &format!("{place} ({})", describe(&s)))?),
    };
    let substitution = p
        .get("substitution")
        .filter(|value| !value.is_null())
        .map(|value| {
            if pin.is_some() || !matches!(s, Source::Pr { .. }) {
                return Err(fail(format!("{place}: substitution requires an unpinned pull request")));
            }
            let value: Substitution = serde_json::from_value(value.clone())
                .map_err(|e| fail(format!("{place}: invalid substitution: {e}")))?;
            if !is_branch_name(&value.branch)
                || value.fork.is_empty()
                || value.fork.chars().any(char::is_control)
                || !is_full_sha(&value.original_head)
                || !is_full_sha(&value.original_upstream)
            {
                return Err(fail(format!(
                    "{place}: substitution requires a branch, fork and two full commit SHAs"
                )));
            }
            Ok(value)
        })
        .transpose()?;
    Ok(Patch {
        substitution,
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
            pin: None,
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
                substitution: None,
                pin: None,
                acceptance: None,
            },
            Patch {
                source: Source::Branch { name: "mine".into() },
                description: "Mine".into(),
                added: "2026-11-04".into(),
                substitution: None,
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
                substitution: None,
                pin: None,
                acceptance: None,
            },
            retired: "2026-11-04".into(),
            reason: "merged".into(),
        }];
        saved.harness = Some(HarnessConfig {
            command: HarnessCommand {
                command: Some(vec!["claude".into(), "-p".into()]),
                kind: Some("claude".into()),
            },
            timeout: Some(Timeout::Text("1h30m".into())),
            attempts: Some(2),
            tasks: Some(HarnessTasks {
                rebase: Some(HarnessCommand {
                    command: None,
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
        s.write(&json!({ "version": 2, "upstream": up(), "harness": { "kind": "plain" } }));
        assert!(err(&s.0).ends_with("harness.command is required when kind is plain"));
        s.write(&json!({ "version": 2, "upstream": up(), "harness": { "timeout": "15m" } }));
        assert_eq!(load(&s.0).unwrap().unwrap().harness.unwrap().command.kind, None);
        // A present harness must be an object, not a stand-in for "no agent".
        for bad in [json!(null), json!([]), json!("claude")] {
            s.write(&json!({ "version": 2, "upstream": up(), "harness": bad }));
            assert!(err(&s.0).ends_with("harness must be an object"), "{bad}");
        }
        // The program must be named; a later empty argument is kept.
        s.write(&json!({ "version": 2, "upstream": up(), "harness": { "command": [""] } }));
        assert!(err(&s.0).contains("harness.command must be a non-empty array of strings"));
        s.write(&json!({ "version": 2, "upstream": up(), "harness": { "command": ["h", ""] } }));
        assert_eq!(
            load(&s.0).unwrap().unwrap().harness.unwrap().command.command,
            Some(vec!["h".to_string(), String::new()])
        );
        // The runner counts attempts in 32 bits.
        s.write(&json!({ "version": 2, "upstream": up(), "harness": { "attempts": 4294967296u64 } }));
        assert!(err(&s.0).ends_with("harness.attempts must be at most 4294967295"));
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
        // A known kind alone uses its built-in call; `plain` has none.
        for kind in ["claude", "codex", "pi", "opencode"] {
            s.write(&json!({ "version": 2, "upstream": up(), "harness": { "kind": kind } }));
            let h = load(&s.0).unwrap().unwrap().harness.unwrap();
            assert_eq!((h.command.kind.as_deref(), h.command.command), (Some(kind), None));
        }
    }

    #[test]
    fn a_task_entry_must_name_a_kind_or_a_command_and_limits_stay_top_level() {
        let s = Scratch::new("tasks");
        let with = |task: Value| {
            s.write(
                &json!({ "version": 2, "upstream": up(), "harness": { "kind": "claude", "tasks": { "check": task } } }),
            )
        };
        // An entry that sets neither kind nor command counts as none: it loads
        // as absent, and the check task runs the top-level agent (spec 015,
        // settings table).
        with(json!({}));
        let list = load(&s.0).unwrap().unwrap();
        let h = list.harness.as_ref().unwrap();
        assert!(h.tasks.is_none(), "an empty entry is as good as none");
        assert_eq!(
            crate::harness::select::configured(Some(h), crate::harness::select::Task::Check)
                .expect("the top-level agent applies")
                .kind,
            "claude"
        );
        // A value that is not an object is a mistake, not an absent entry.
        with(json!("junk"));
        assert!(err(&s.0).ends_with("harness.tasks.check must be an object"));
        with(json!({ "kind": "plain" }));
        assert!(err(&s.0).ends_with("harness.tasks.check.command is required when kind is plain"));
        with(json!({ "timeout": "10m" }));
        assert!(err(&s.0).ends_with("harness.tasks.check.timeout is not a task setting (kind, command)"));
        with(json!({ "attempts": 2 }));
        assert!(err(&s.0).ends_with("harness.tasks.check.attempts is not a task setting (kind, command)"));
        with(json!({ "kind": "claude" }));
        let h = load(&s.0).unwrap().unwrap().harness.unwrap();
        assert_eq!(h.tasks.unwrap().check.unwrap().command, None);
        with(json!({ "command": ["h"] }));
        let h = load(&s.0).unwrap().unwrap().harness.unwrap();
        assert_eq!(h.tasks.unwrap().check.unwrap().kind, None);
    }

    #[test]
    fn the_old_timeout_key_is_refused_with_the_new_name() {
        let s = Scratch::new("timeout-old");
        s.write(&json!({ "version": 2, "upstream": up(), "harness": { "command": ["h"], "timeout_seconds": 900 } }));
        assert!(err(&s.0).ends_with(": harness.timeout_seconds is now harness.timeout"));
        s.write(&json!({ "version": 2, "upstream": up(), "harness": { "command": ["h"], "timeout": "1h30m" } }));
        let h = load(&s.0).unwrap().unwrap().harness.unwrap();
        assert_eq!(h.timeout, Some(Timeout::Text("1h30m".into())));
        s.write(&json!({ "version": 2, "upstream": up(), "harness": { "command": ["h"], "timeout": 900 } }));
        let h = load(&s.0).unwrap().unwrap().harness.unwrap();
        assert_eq!(h.timeout, Some(Timeout::Seconds(900)));
        for bad in [json!("ten"), json!("0s"), json!(0), json!(-1), json!(1.5), json!(true)] {
            s.write(&json!({ "version": 2, "upstream": up(), "harness": { "command": ["h"], "timeout": bad } }));
            assert!(err(&s.0).contains("harness.timeout must be a duration"), "{bad}");
        }
    }

    /// The places come from the list a command read; a file edited since then
    /// is not changed at them (issue #28).
    #[test]
    fn a_list_edited_since_it_was_read_is_not_changed_by_place() {
        let s = Scratch::new("edited-since");
        let mut list = create(widget());
        for name in ["one", "two"] {
            list.patches.push(Patch {
                source: Source::Branch { name: name.into() },
                description: name.into(),
                added: "2026-11-04".into(),
                substitution: None,
                pin: None,
                acceptance: None,
            });
        }
        let read = list.patches.clone();
        list.patches.reverse();
        save(&s.0, &list).unwrap();
        let before = std::fs::read_to_string(Paths::new(&s.0).patch_list()).unwrap();
        let retired = RetiredPatch {
            patch: read[0].clone(),
            retired: "2026-11-05".into(),
            reason: "no".into(),
        };
        for tried in [
            save_retired(&s.0, &read, 0, &retired),
            save_order(&s.0, &read, &list.patches),
            save_added(&s.0, &read, &read[0], 1),
        ] {
            let message = tried.unwrap_err().to_string();
            assert!(message.contains("changed in the meantime"), "{message}");
        }
        assert_eq!(std::fs::read_to_string(Paths::new(&s.0).patch_list()).unwrap(), before);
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
    fn the_publish_target_reads_back_as_written_and_an_absent_one_stays_absent() {
        let s = Scratch::new("publish");
        let base = create(widget());
        save(&s.0, &base).unwrap();
        assert_eq!(load(&s.0).unwrap().unwrap().publish, None);
        assert!(!std::fs::read_to_string(s.file()).unwrap().contains("publish"));
        for target in [
            PublishTarget {
                remote: Some("downstream".into()),
                branch: "main".into(),
            },
            PublishTarget {
                remote: None,
                branch: "release/2026".into(),
            },
        ] {
            let mut list = base.clone();
            list.publish = Some(target.clone());
            save(&s.0, &list).unwrap();
            let raw: Value = serde_json::from_str(&std::fs::read_to_string(s.file()).unwrap()).unwrap();
            assert_eq!(raw["publish"]["branch"], json!(target.branch));
            // The remote is written only when the user wrote it.
            assert_eq!(raw["publish"].get("remote").is_some(), target.remote.is_some());
            // After `tree` and before `patches`, as the file lists keys.
            let keys: Vec<&String> = raw.as_object().unwrap().keys().collect();
            let at = |k: &str| keys.iter().position(|x| *x == k).unwrap();
            assert!(
                at("rebase") < at("publish") && at("publish") < at("patches"),
                "{keys:?}"
            );
            let loaded = load(&s.0).unwrap().unwrap();
            assert_eq!(loaded.publish, Some(target));
            // A command that loads and saves the list (add, remove, move) keeps it.
            let mut again = loaded.clone();
            again.patches.push(Patch {
                source: Source::Branch { name: "mine".into() },
                description: "Mine".into(),
                added: "2026-12-10".into(),
                substitution: None,
                pin: None,
                acceptance: None,
            });
            save(&s.0, &again).unwrap();
            assert_eq!(load(&s.0).unwrap().unwrap().publish, loaded.publish);
        }
    }

    #[test]
    fn a_publish_target_of_the_wrong_shape_is_refused_one_naming_upstream_is_not() {
        let s = Scratch::new("publish-shape");
        let with = |publish: Value| s.write(&json!({ "version": 2, "upstream": up(), "publish": publish }));
        with(json!("downstream/main"));
        assert!(err(&s.0).ends_with(": publish must be an object with a branch and an optional remote"));
        for branch in [
            json!(null),
            json!(""),
            json!("bad..name"),
            json!("-x"),
            json!("a b"),
            json!("x.lock"),
            json!(3),
        ] {
            s.write(&json!({ "version": 2, "upstream": up(), "publish": { "branch": branch } }));
            assert!(
                err(&s.0).ends_with(": publish.branch must be a valid branch name"),
                "{branch}"
            );
        }
        for remote in [
            json!(""),
            json!(" "),
            json!(1),
            json!("--upload-pack=touch x"),
            json!("my remote"),
            json!("git@github.com:me/widget.git"),
            json!("https://github.com/me/widget"),
            json!("a\nb"),
            json!("/srv/git/widget.git"),
            json!("../widget"),
            json!("a..b"),
        ] {
            with(json!({ "remote": remote, "branch": "main" }));
            assert!(
                err(&s.0).ends_with(": publish.remote must be the name of a git remote"),
                "{remote}"
            );
        }
        // Loading checks the shape only: `list` and `status` must still show a target to fix (FR-002).
        with(json!({ "remote": "upstream", "branch": "main" }));
        assert_eq!(
            load(&s.0).unwrap().unwrap().publish,
            Some(PublishTarget {
                remote: Some("upstream".into()),
                branch: "main".into()
            })
        );
        with(json!({ "branch": "debaser" }));
        assert_eq!(load(&s.0).unwrap().unwrap().publish.unwrap().remote, None);
    }

    #[test]
    fn branch_names_follow_gits_rules() {
        for good in ["main", "release/2026", "feature/x-y_z", "v1.2", "a@b"] {
            assert!(is_branch_name(good), "{good}");
        }
        for bad in [
            "", "-x", "@", "HEAD", "a@{1}", "a..b", "a/", "/a", "a//b", "a.", ".a", "a/.b", "a.lock", "a b", "a~1",
            "a^", "a:b", "a?", "a*", "a[", "a\\b", "a\tb",
        ] {
            assert!(!is_branch_name(bad), "{bad:?}");
        }
    }

    #[test]
    fn an_upstream_pin_reads_back_as_written() {
        let s = Scratch::new("pin");
        let mut list = create(widget());
        for tag in [Some("v1.2.3".to_string()), None] {
            list.upstream.pin = Some(UpstreamPin {
                commit: "3f2a1b0c0d9e8f7a6b5c4d3e2f1a0b9c8d7e6f5a".into(),
                tag: tag.clone(),
            });
            save(&s.0, &list).unwrap();
            let raw: Value = serde_json::from_str(&std::fs::read_to_string(s.file()).unwrap()).unwrap();
            assert_eq!(raw["upstream"]["pin"].get("tag").is_some(), tag.is_some());
            assert_eq!(load(&s.0).unwrap().unwrap(), list);
        }
        let pin = list.upstream.pin.clone().unwrap();
        assert_eq!(pin.named(), "3f2a1b0");
        let tagged = UpstreamPin {
            tag: Some("v1.2.3".into()),
            ..pin
        };
        assert_eq!(tagged.named(), "v1.2.3 (3f2a1b0)");
    }

    #[test]
    fn an_unpinned_list_keeps_its_bytes() {
        let s = Scratch::new("unpinned");
        let text = serde_json::to_string_pretty(&json!({
            "$schema": SCHEMA_URL, "version": 2,
            "upstream": { "repo": "acme/widget", "remote": "upstream", "branch": "main" },
            "branch": "debaser", "rebase": "all", "patches": [], "retired": []
        }))
        .unwrap()
            + "\n";
        std::fs::write(s.file(), &text).unwrap();
        let list = load(&s.0).unwrap().unwrap();
        assert_eq!(list.upstream.pin, None);
        save(&s.0, &list).unwrap();
        assert_eq!(std::fs::read_to_string(s.file()).unwrap(), text);
    }

    #[test]
    fn a_bad_upstream_pin_is_refused() {
        let s = Scratch::new("bad-pin");
        let with = |pin: Value| {
            s.write(&json!({ "version": 2,
                "upstream": { "repo": "acme/widget", "branch": "main", "pin": pin } }))
        };
        with(json!({ "commit": "3f2a1b0" }));
        assert!(err(&s.0).ends_with(": upstream.pin.commit must be a full commit SHA"));
        with(json!({ "commit": "3F2A1B0C0D9E8F7A6B5C4D3E2F1A0B9C8D7E6F5A" }));
        assert!(err(&s.0).ends_with(": upstream.pin.commit must be a full commit SHA"));
        with(json!({ "tag": "v1" }));
        assert!(err(&s.0).ends_with(": upstream.pin.commit must be a full commit SHA"));
        for tag in [json!(""), json!("v 1"), json!(3)] {
            with(json!({ "commit": "a".repeat(40), "tag": tag }));
            assert!(err(&s.0).ends_with(": upstream.pin.tag must be a tag name"), "{tag}");
        }
        with(json!("v1.2.3"));
        assert!(err(&s.0).ends_with(": upstream.pin must be an object with a commit and an optional tag"));
    }

    /// The schema of the pin fields admits JSON `null` beside absence, and so
    /// does the loader: `null` reads as no pin, as serde reads it back, and
    /// saving writes the field away entirely.
    #[test]
    fn a_null_pin_reads_as_no_pin() {
        let s = Scratch::new("null-pin");
        s.write(&json!({ "version": 2,
            "upstream": { "repo": "acme/widget", "branch": "main", "pin": null },
            "patches": [ { "source": { "kind": "branch", "name": "mine" },
                          "description": "one", "added": "2026-11-02", "pin": null } ] }));
        let list = load(&s.0).unwrap().unwrap();
        assert_eq!(list.upstream.pin, None);
        assert_eq!(list.patches[0].pin, None);
        s.write(&json!({ "version": 2,
            "upstream": { "repo": "acme/widget", "branch": "main",
                          "pin": { "commit": "a".repeat(40), "tag": null } } }));
        let pin = load(&s.0).unwrap().unwrap().upstream.pin.unwrap();
        assert_eq!(pin.tag, None);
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
        s.write(&json!({ "version": 2, "upstream": up(), "harness": { "command": ["h"], "timeout": "0s" } }));
        assert!(err(&s.0).ends_with(": harness.timeout must be a duration: 900, 90s, 10m or 1h30m"));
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
