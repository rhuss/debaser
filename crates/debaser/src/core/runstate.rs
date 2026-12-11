//! The run state `run.json`, format v2 (port of `src/core/runstate.ts`;
//! data-model.md "Run state").
//!
//! It exists only while a run is running or stopped, and has no readers outside
//! debaser, so it is restructured to match the Rust types: the start of the run
//! is one object, the phase carries its own cursors, and the stop carries its
//! failure.

use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::core::errors::{Error, Exit, Result};
use crate::core::json::{require_version, write_json_atomic};
use crate::core::patchlist::{AcceptanceCheck, Source};
use crate::core::paths::Paths;
use crate::git::snapshot::Snapshot;
use crate::github::gh::PrState;
use crate::plugins::harness::Usage;
use crate::timings::{Command, Timing};

/// The run state format this debaser reads and writes.
pub const VERSION: u64 = 2;

/// Where a run started: what rollback puts back.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Start {
    /// The integration branch's commit before the run; `None` on the first build.
    pub tip: Option<String>,
    /// HEAD of the checkout before the run, for the install trigger and a first-run rollback.
    pub head: String,
    /// The branch checked out before the run.
    pub branch: Option<String>,
    /// The saved copy of the installed artifact (`work/artifact.start`), or `None`.
    pub artifact: Option<String>,
    /// The absolute, realpath'd build directory the run works in (FR-014).
    pub tree: Option<String>,
}

/// The upstream commit the run builds on.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpstreamTip {
    /// The remote-tracking ref, e.g. `refs/remotes/upstream/main`.
    pub r#ref: String,
    pub tip: String,
}

/// Where a run is, with the cursors that phase needs, tagged by `name`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "name", rename_all = "lowercase")]
pub enum Phase {
    /// Rebasing own branches onto upstream: `targets[cursor]` is next, `stop` the
    /// rebase conflict or check the run stopped at.
    Rebase {
        targets: Vec<RebaseTarget>,
        cursor: usize,
        stop: Option<Box<RebaseStop>>,
    },
    /// Merging the plan: `plan[cursor]` is next.
    Merge { cursor: usize },
    /// Running the recipe's steps: `step` is the one running or failed, `attempts`
    /// the harness tries at it so far.
    Verify { step: Option<String>, attempts: u32 },
    /// Running acceptance checks: `plan[cursor]` is the patch whose check runs.
    Accept { cursor: usize },
    /// Writing the report.
    Report,
    /// Rolling back a stopped run.
    Rollback,
}

impl Phase {
    /// The phase's name, as 0.1.2's `phase` field spelled it.
    pub fn name(&self) -> &'static str {
        match self {
            Phase::Rebase { .. } => "rebase",
            Phase::Merge { .. } => "merge",
            Phase::Verify { .. } => "verify",
            Phase::Accept { .. } => "accept",
            Phase::Report => "report",
            Phase::Rollback => "rollback",
        }
    }
}

/// Why a planned patch is not merged.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Skip {
    /// Its PR is merged upstream.
    Merged,
    /// Upstream already contains its commits.
    Contained,
}

/// A patch as the run fetched it: what to merge and how it was resolved.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlannedPatch {
    pub source: Source,
    pub display: String,
    pub description: String,
    /// The commit to merge, or `None` for a patch skipped before merging.
    pub commit: Option<String>,
    pub r#ref: String,
    pub pr_link: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pr_body: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pr_state: Option<PrState>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pin: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub acceptance: Option<AcceptanceCheck>,
    pub skip: Option<Skip>,
    /// Its merge commit on the integration branch, once merged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub merge: Option<String>,
}

/// A patch merged into the build, as the report and the harness prompts name it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BuildPatch {
    pub source: String,
    pub commit: String,
    pub description: String,
}

/// Something worth telling in the report.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Event {
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub patch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

/// Who resolved a conflict.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ConflictBy {
    User,
    Harness,
    Rerere,
}

/// A merge that conflicted, and who resolved it (`None` while unresolved).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Conflict {
    pub patch: String,
    pub files: Vec<String>,
    pub by: Option<ConflictBy>,
}

/// How a failure is pinned on patches.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum AttributionKind {
    BuildDrift,
    BuildClash,
}

/// A patch a failure points at, and the others it clashes with.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Attribution {
    pub kind: AttributionKind,
    pub patch: String,
    pub others: Vec<String>,
}

/// Who made a fix.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FixBy {
    Agent,
    User,
}

/// A fix commit on top of the merges; `log` keeps the failing output it answered.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Fix {
    pub step: String,
    pub commit: String,
    pub by: FixBy,
    pub files: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub log: Option<String>,
    /// Set for an acceptance fix: the patch whose check it answered.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub acceptance: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attribution: Option<Vec<Attribution>>,
}

/// The failing step (or acceptance check) a run stopped at, and the patches it
/// points at, worked out once for the tree at `head`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StopFailure {
    pub step: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub acceptance: Option<String>,
    pub head: String,
    pub log: String,
    pub attribution: Vec<Attribution>,
}

/// Where a run stopped: its exit code and the tree as it was then. The failure
/// it stopped at is [`RunState::stop_failure`], which outlives the stop.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stop {
    pub code: i32,
    pub snapshot: Snapshot,
}

/// What a harness call was asked to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum HarnessTask {
    Conflict,
    Check,
    Acceptance,
    RebaseConflict,
    RebaseCheck,
}

impl HarnessTask {
    /// The task's name, as prompt files and `DEBASER_TASK` spell it.
    pub fn as_str(self) -> &'static str {
        match self {
            HarnessTask::Conflict => "conflict",
            HarnessTask::Check => "check",
            HarnessTask::Acceptance => "acceptance",
            HarnessTask::RebaseConflict => "rebase-conflict",
            HarnessTask::RebaseCheck => "rebase-check",
        }
    }
}

/// The harness call in progress, so `continue` can tell what it changed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HarnessCall {
    /// `conflict`, `check` or `acceptance`.
    pub kind: HarnessTask,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub patch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<String>,
    pub attempt: u32,
    pub head: String,
    pub snapshot: Snapshot,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub files: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub log: Option<String>,
}

/// One finished harness call, for the report and the live view.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HarnessUse {
    pub call: u32,
    pub kind: HarnessTask,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub patch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    pub attempt: u32,
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// The call's duration in seconds, to a tenth.
    pub seconds: f64,
    pub usage: Option<Usage>,
}

/// The run's harness calls.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Harness {
    /// Harness calls made, numbering the prompt files.
    pub calls: u32,
    /// The call in progress.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current: Option<HarnessCall>,
    /// The finished calls.
    #[serde(default)]
    pub uses: Vec<HarnessUse>,
}

/// How an acceptance check came out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AcceptanceOutcome {
    Pass,
    Fail,
    Flaky,
    None,
    Skipped,
    Fixed,
}

/// One patch's acceptance check.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AcceptanceResult {
    pub patch: String,
    pub result: AcceptanceOutcome,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub log: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit: Option<i32>,
}

/// What happened to one own branch in a rebase.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RebaseOutcome {
    Rebased,
    Current,
    Skipped,
    Failed,
}

/// How a rebase got through its conflicts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RebaseHow {
    Clean,
    Rerere,
    Harness,
    User,
}

/// What became of a rebased branch's push.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PushOutcome {
    Pushed,
    Refused,
}

/// A check that failed once on a rebased branch and passed when run again.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FlakyStep {
    pub step: String,
    pub log: String,
}

/// What happened to one own patch branch in a rebase phase or run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RebaseResult {
    pub patch: String,
    pub branch: String,
    pub from: String,
    pub to: Option<String>,
    pub lease: String,
    pub outcome: RebaseOutcome,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub how: Option<RebaseHow>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub log: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fixes: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flaky: Option<Vec<FlakyStep>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktree: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rebasable_there: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diverged: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created: Option<bool>,
    /// The push of the rebased branch; `None` before the push was offered.
    #[serde(default)]
    pub push: Option<PushOutcome>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub push_detail: Option<String>,
}

/// An own branch the rebase phase is about to rebase.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RebaseTarget {
    pub patch: String,
    pub branch: String,
    pub from: String,
    pub lease: String,
    pub local: Option<String>,
    pub conflicts: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktree: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending: Option<bool>,
}

/// The rebase a run stopped at, in its own worktree.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RebaseStop {
    pub target: RebaseTarget,
    pub worktree: String,
    pub commit: String,
    pub files: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
}

/// The published head a run's start check found (FR-013), tagged by `kind`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Seen {
    /// The published branch did not exist.
    Absent,
    /// It was at `commit`.
    At { commit: String },
}

/// What a run was asked to do about publishing (spec 009), kept so `continue`
/// honors it (FR-006). Present only when the patch list has a publish target.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PublishRun {
    /// `--publish` or `--adopt` was given; false when only a target is set (a terminal may still ask).
    pub requested: bool,
    /// `--adopt` was given: consent for the foreign commits up to the head the start check saw.
    pub adopt: bool,
    /// The published head the start check found; `None` when the check did not run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seen: Option<Seen>,
}

/// What a run did about publishing (data-model.md "Publication").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PublishOutcome {
    /// A publish commit was pushed.
    Published,
    /// The published head already holds this build's content.
    Unchanged,
    /// No `--publish`, and no terminal to ask (or the published branch could not be fetched to ask).
    NotRequested,
    /// A no to the publish or consent question.
    Declined,
    /// Consent was needed, none given, and no terminal to ask.
    Refused,
    /// Fetching, committing or pushing failed.
    Failed,
}

impl PublishOutcome {
    /// The outcome as `result.json` spells it.
    pub fn as_str(self) -> &'static str {
        match self {
            PublishOutcome::Published => "published",
            PublishOutcome::Unchanged => "unchanged",
            PublishOutcome::NotRequested => "not-requested",
            PublishOutcome::Declined => "declined",
            PublishOutcome::Refused => "refused",
            PublishOutcome::Failed => "failed",
        }
    }
}

/// The publication record of a run or of `debaser publish` (FR-020): kept in
/// `run.json` until the report is written, and printed in `result.json`'s shape.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Publication {
    pub outcome: PublishOutcome,
    /// The publish remote.
    pub remote: String,
    /// The published branch.
    pub branch: String,
    /// The build commit.
    pub build: String,
    /// The published head the publish was based on; `None` for a new branch or one that could not be fetched.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub head: Option<String>,
    /// The publish commit pushed (`published` only).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
    /// Commits on the published branch debaser did not publish.
    pub foreign: usize,
    /// Why it was not published.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// A `not-requested` publish of a run with no terminal to ask: its summary
    /// line says how to publish rather than why it could not. Only for the
    /// line; the record carries the reason.
    #[serde(skip)]
    pub no_terminal: bool,
}

impl Publication {
    /// The exit code the outcome gives (Key Entities "Publication outcome").
    pub fn exit(&self) -> Exit {
        match self.outcome {
            PublishOutcome::Refused | PublishOutcome::Failed => Exit::Usage,
            _ => Exit::Ok,
        }
    }
}

/// A run's state, saved after every step so `continue` and `rollback` can pick it up.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RunState {
    /// The format version, always 2.
    pub version: u64,
    pub command: Command,
    pub started_at: String,
    pub report_dir: String,
    pub start: Start,
    pub upstream: UpstreamTip,
    pub phase: Phase,
    pub push: bool,
    pub plan: Vec<PlannedPatch>,
    pub merged: Vec<BuildPatch>,
    pub events: Vec<Event>,
    pub conflicts: Vec<Conflict>,
    pub fixes: Vec<Fix>,
    pub acceptance: Vec<AcceptanceResult>,
    /// Harness tries per failing acceptance check, by patch, kept across reruns
    /// until it passes (spec 002, FR-021). Not inside `Phase::Accept`: `continue` sends an
    /// accept stop back to `verify`, and the tries must survive that.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub accept_attempts: BTreeMap<String, u32>,
    pub stop: Option<Stop>,
    /// The failing step (or acceptance check) the last stop worked out, `None`
    /// when it stopped for something else. `continue` clears `stop` but keeps
    /// this (0.1.2's `stopFailure`): a stop at the same failure and head reuses
    /// it, and `continue` reads it to commit the user's fix.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stop_failure: Option<StopFailure>,
    pub harness: Harness,
    pub timing: Timing,
    /// What happened to the own branches, once a rebase phase ran; `None` for a
    /// build that rebased nothing (`--rebase off`), which the report tells apart.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rebased: Option<Vec<RebaseResult>>,
    /// What the run was asked to do about publishing; only with a publish target (spec 009).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub publish: Option<PublishRun>,
    /// What the run did about publishing, once it finished.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub publication: Option<Publication>,
    /// With a publish target: the integration branch tip every step and check
    /// passed, kept once the run reaches its report, so a `finish` that
    /// `continue` runs again publishes it and not what an after-build command
    /// committed since (SC-002).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verified: Option<String>,
}

impl RunState {
    /// A run that is about to start, in `phase`.
    pub fn new(command: Command, started_at: String, start: Start, upstream: UpstreamTip, phase: Phase) -> RunState {
        RunState {
            version: VERSION,
            command,
            started_at,
            report_dir: String::new(),
            start,
            upstream,
            phase,
            push: false,
            plan: Vec::new(),
            merged: Vec::new(),
            events: Vec::new(),
            conflicts: Vec::new(),
            fixes: Vec::new(),
            acceptance: Vec::new(),
            accept_attempts: BTreeMap::new(),
            stop: None,
            stop_failure: None,
            harness: Harness::default(),
            timing: Timing::default(),
            rebased: None,
            publish: None,
            publication: None,
            verified: None,
        }
    }

    /// How many patches of the plan the merge phase has gone through: its cursor
    /// while merging, all of them after it, none before it (0.1.2's `run.cursor`).
    pub fn merge_cursor(&self) -> usize {
        match &self.phase {
            Phase::Rebase { .. } => 0,
            Phase::Merge { cursor } => *cursor,
            _ => self.plan.len(),
        }
    }

    /// The step running or failed in the verify phase (0.1.2's `run.step`).
    pub fn step(&self) -> Option<&str> {
        match &self.phase {
            Phase::Verify { step, .. } => step.as_deref(),
            _ => None,
        }
    }
}

/// The run state in `dir`, or `None` when no run is running or stopped.
pub fn load_run(dir: &Path) -> Result<Option<RunState>> {
    let path = Paths::new(dir).run();
    let shown = path.display().to_string();
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(Error::msg(format!("{shown}: {e}"))),
    };
    let raw: Value = serde_json::from_str(&text).map_err(|e| Error::msg(format!("{shown}: {e}")))?;
    if !raw.is_object() {
        return Err(Error::msg(format!("{shown}: expected an object")));
    }
    require_version(&raw, &shown, VERSION)?;
    serde_json::from_value(raw)
        .map(Some)
        .map_err(|e| Error::msg(format!("{shown}: {e}")))
}

/// Saves the run state to `dir` (atomically), creating `dir` when needed.
pub fn save_run(dir: &Path, run: &RunState) -> Result<()> {
    std::fs::create_dir_all(dir)?;
    write_json_atomic(&Paths::new(dir).run(), run)
}

/// Removes the run state; a missing one is fine.
pub fn clear_run(dir: &Path) -> Result<()> {
    match std::fs::remove_file(Paths::new(dir).run()) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::path::PathBuf;

    struct Scratch(PathBuf);
    impl Scratch {
        fn new(tag: &str) -> Scratch {
            let p = std::env::temp_dir().join(format!("debaser-runstate-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&p);
            Scratch(p)
        }
    }
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn sample() -> RunState {
        let mut run = RunState::new(
            Command::Build,
            "2026-11-30T10:00:00.000Z".into(),
            Start {
                tip: Some("a".repeat(40)),
                head: "b".repeat(40),
                branch: Some("debaser".into()),
                artifact: None,
                tree: Some("/work/widget".into()),
            },
            UpstreamTip {
                r#ref: "refs/remotes/upstream/main".into(),
                tip: "c".repeat(40),
            },
            Phase::Verify {
                step: Some("test".into()),
                attempts: 1,
            },
        );
        run.report_dir = "/dir/reports/20261130-100000".into();
        run.plan.push(PlannedPatch {
            source: Source::Pr {
                repo: "acme/widget".into(),
                number: 109,
            },
            display: "acme/widget#109".into(),
            description: "Jump".into(),
            commit: Some("d".repeat(40)),
            r#ref: "refs/debaser/acme/widget/pull/109".into(),
            pr_link: Some("https://github.com/acme/widget/pull/109".into()),
            pr_body: Some(String::new()),
            pr_state: Some(PrState::Open),
            pin: None,
            acceptance: None,
            skip: None,
            merge: Some("e".repeat(40)),
        });
        run.conflicts.push(Conflict {
            patch: "acme/widget#109".into(),
            files: vec!["src/a.ts".into()],
            by: None,
        });
        run.stop = Some(Stop {
            code: 3,
            snapshot: [("src/a.ts".to_string(), "M 0123456789abcdef".to_string())].into(),
        });
        run.stop_failure = Some(StopFailure {
            step: "test".into(),
            acceptance: None,
            head: "f".repeat(40),
            log: "steps/test.log".into(),
            attribution: vec![Attribution {
                kind: AttributionKind::BuildClash,
                patch: "acme/widget#109".into(),
                others: vec![],
            }],
        });
        run.harness.calls = 1;
        run.harness.uses.push(HarnessUse {
            call: 1,
            kind: HarnessTask::RebaseCheck,
            patch: None,
            step: Some("test".into()),
            branch: Some("mine".into()),
            attempt: 1,
            ok: false,
            reason: Some("timed out".into()),
            seconds: 12.3,
            usage: None,
        });
        run.accept_attempts.insert("acme/widget#109".into(), 2);
        run.timing.active_ms = 1500;
        run
    }

    #[test]
    fn a_saved_run_reads_back_the_same_and_a_cleared_one_is_gone() {
        let s = Scratch::new("roundtrip");
        assert_eq!(load_run(&s.0).unwrap(), None);
        let run = sample();
        save_run(&s.0, &run).unwrap();
        assert_eq!(load_run(&s.0).unwrap(), Some(run));
        clear_run(&s.0).unwrap();
        assert_eq!(load_run(&s.0).unwrap(), None);
        clear_run(&s.0).unwrap();
    }

    #[test]
    fn the_file_has_version_2_first_snake_case_keys_and_a_tagged_phase() {
        let s = Scratch::new("layout");
        save_run(&s.0, &sample()).unwrap();
        let text = std::fs::read_to_string(s.0.join("run.json")).unwrap();
        assert!(text.starts_with("{\n  \"version\": 2,\n  \"command\": \"build\",\n  \"started_at\": "));
        assert!(text.ends_with("}\n"));
        let raw: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(raw["phase"], json!({ "name": "verify", "step": "test", "attempts": 1 }));
        assert_eq!(
            raw["stop"],
            json!({ "code": 3, "snapshot": { "src/a.ts": "M 0123456789abcdef" } })
        );
        assert_eq!(raw["stop_failure"]["attribution"][0]["kind"], json!("build-clash"));
        assert!(raw.get("rebased").is_none());
        assert_eq!(raw["harness"]["uses"][0]["kind"], json!("rebase-check"));
        assert_eq!(raw["harness"]["uses"][0]["usage"], Value::Null);
        assert_eq!(raw["conflicts"][0]["by"], Value::Null);
        assert_eq!(raw["plan"][0]["pr_state"], json!("OPEN"));
        assert_eq!(
            raw["plan"][0]["source"],
            json!({ "kind": "pr", "repo": "acme/widget", "number": 109 })
        );
        assert_eq!(raw["timing"]["active_ms"], json!(1500));
        for key in ["startedAt", "reportDir", "stopFailure", "harnessUsage", "kind"] {
            assert!(raw.get(key).is_none(), "{key}");
        }
    }

    #[test]
    fn a_run_without_publishing_has_no_publish_keys_and_an_old_run_json_still_loads() {
        let s = Scratch::new("publish-absent");
        save_run(&s.0, &sample()).unwrap();
        let text = std::fs::read_to_string(s.0.join("run.json")).unwrap();
        let raw: Value = serde_json::from_str(&text).unwrap();
        assert!(raw.get("publish").is_none() && raw.get("publication").is_none() && raw.get("verified").is_none());
        // A run.json written before publishing existed loads, with neither set.
        let loaded = load_run(&s.0).unwrap().unwrap();
        assert_eq!((loaded.publish, loaded.publication), (None, None));
    }

    #[test]
    fn a_run_with_publishing_round_trips_with_tagged_seen_and_kebab_case_outcomes() {
        let s = Scratch::new("publish-roundtrip");
        let mut run = sample();
        run.publish = Some(PublishRun {
            requested: true,
            adopt: true,
            seen: Some(Seen::At { commit: "a".repeat(40) }),
        });
        run.publication = Some(Publication {
            outcome: PublishOutcome::NotRequested,
            remote: "downstream".into(),
            branch: "main".into(),
            build: "b".repeat(40),
            head: None,
            commit: None,
            foreign: 0,
            reason: Some("x".into()),
            no_terminal: false,
        });
        run.verified = Some("c".repeat(40));
        save_run(&s.0, &run).unwrap();
        let raw: Value = serde_json::from_str(&std::fs::read_to_string(s.0.join("run.json")).unwrap()).unwrap();
        assert_eq!(raw["verified"], json!("c".repeat(40)));
        assert_eq!(
            raw["publish"],
            json!({ "requested": true, "adopt": true, "seen": { "kind": "at", "commit": "a".repeat(40) } })
        );
        assert_eq!(raw["publication"]["outcome"], json!("not-requested"));
        assert!(raw["publication"].get("head").is_none() && raw["publication"].get("commit").is_none());
        assert_eq!(load_run(&s.0).unwrap(), Some(run.clone()));
        run.publish.as_mut().unwrap().seen = Some(Seen::Absent);
        assert_eq!(serde_json::to_value(Seen::Absent).unwrap(), json!({ "kind": "absent" }));
        run.publish.as_mut().unwrap().seen = None;
        assert!(serde_json::to_value(&run.publish).unwrap().get("seen").is_none());
    }

    #[test]
    fn refused_and_failed_publications_exit_1_the_others_0() {
        let all = [
            (PublishOutcome::Published, "published", Exit::Ok),
            (PublishOutcome::Unchanged, "unchanged", Exit::Ok),
            (PublishOutcome::NotRequested, "not-requested", Exit::Ok),
            (PublishOutcome::Declined, "declined", Exit::Ok),
            (PublishOutcome::Refused, "refused", Exit::Usage),
            (PublishOutcome::Failed, "failed", Exit::Usage),
        ];
        for (outcome, name, exit) in all {
            let p = Publication {
                outcome,
                remote: "origin".into(),
                branch: "main".into(),
                build: "c".repeat(40),
                head: None,
                commit: None,
                foreign: 0,
                reason: None,
                no_terminal: false,
            };
            assert_eq!(p.exit(), exit, "{name}");
            assert_eq!(outcome.as_str(), name);
            assert_eq!(serde_json::to_value(outcome).unwrap(), json!(name));
        }
    }

    #[test]
    fn every_phase_is_tagged_by_its_name() {
        let target = RebaseTarget {
            patch: "mine".into(),
            branch: "mine".into(),
            from: "a".into(),
            lease: "a".into(),
            local: None,
            conflicts: true,
            worktree: None,
            pending: None,
        };
        let phases = [
            (
                Phase::Rebase {
                    targets: vec![target],
                    cursor: 0,
                    stop: None,
                },
                "rebase",
            ),
            (Phase::Merge { cursor: 2 }, "merge"),
            (
                Phase::Verify {
                    step: None,
                    attempts: 0,
                },
                "verify",
            ),
            (Phase::Accept { cursor: 1 }, "accept"),
            (Phase::Report, "report"),
            (Phase::Rollback, "rollback"),
        ];
        for (phase, name) in phases {
            let v = serde_json::to_value(&phase).unwrap();
            assert_eq!(v["name"], json!(name));
            assert_eq!(phase.name(), name);
            assert_eq!(serde_json::from_value::<Phase>(v).unwrap(), phase);
        }
        assert_eq!(
            serde_json::to_value(Phase::Report).unwrap(),
            json!({ "name": "report" })
        );
    }

    #[test]
    fn the_merge_cursor_counts_every_patch_after_the_merge_phase() {
        let mut run = sample();
        assert_eq!(run.merge_cursor(), 1);
        assert_eq!(run.step(), Some("test"));
        run.phase = Phase::Merge { cursor: 0 };
        assert_eq!((run.merge_cursor(), run.step()), (0, None));
    }

    #[test]
    fn a_run_from_a_newer_or_an_older_debaser_is_refused() {
        let s = Scratch::new("versions");
        std::fs::create_dir_all(&s.0).unwrap();
        let file = s.0.join("run.json");
        std::fs::write(&file, r#"{"version": 3}"#).unwrap();
        assert!(
            load_run(&s.0)
                .unwrap_err()
                .to_string()
                .ends_with("run.json: version 3 is newer than this debaser understands (2); upgrade debaser")
        );
        std::fs::write(&file, r#"{"kind": "build", "startedAt": "x"}"#).unwrap();
        assert!(
            load_run(&s.0)
                .unwrap_err()
                .to_string()
                .ends_with("run.json: expected version 2, found none")
        );
        std::fs::write(&file, "[]").unwrap();
        assert!(
            load_run(&s.0)
                .unwrap_err()
                .to_string()
                .ends_with("run.json: expected an object")
        );
    }
}
