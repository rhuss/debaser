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
use crate::core::patchlist::{AcceptanceCheck, Source, UpstreamPin};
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
    /// The remote-tracking ref, e.g. `refs/remotes/upstream/main`, or
    /// `refs/debaser/upstream_pin` when the list is pinned (spec 014).
    pub r#ref: String,
    /// The base the run builds on: the pinned commit when pinned, else the branch tip.
    pub tip: String,
    /// The fetched branch tip, only when pinned.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tracked: Option<String>,
    /// The pin the run builds on, only when pinned.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pin: Option<UpstreamPin>,
}

impl UpstreamTip {
    /// How the run's upstream base is named: `<tag> (<short>)` or the short
    /// commit under a pin, the short tip otherwise (spec 014).
    pub fn named(&self) -> String {
        match &self.pin {
            Some(pin) => pin.named(),
            None if self.tip.is_empty() => "none".into(),
            None => self.tip.chars().take(7).collect(),
        }
    }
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub substitution: Option<crate::core::patchlist::Substitution>,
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
    /// The fetch found the local branch an older copy of the copy it fetched
    /// from origin, and planned that copy: the local commit (spec 008). Never
    /// set on a pinned patch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub older: Option<String>,
    /// The run moved the patch's branch to origin's copy (spec 008, FR-010):
    /// the source of `replacedLocal` in the result.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replaced: Option<Replaced>,
    /// With rebasing off: an older copy the run merged at origin's commit
    /// without moving it, and why (spec 011, FR-005, FR-006): the source of
    /// its end block entry.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub held: Option<Held>,
    /// The fetch found the local branch diverged from origin's copy and
    /// planned the local branch (spec 011): the source of its end block entry
    /// when the rebase phase did not report it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub divergence: Option<Divergence>,
}

/// The PR head a substitute was taken from and the commit selected for this run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SubstitutedCommit {
    pub branch: String,
    pub original_head: String,
    pub effective_commit: Option<String>,
}

impl PlannedPatch {
    pub fn substituted_commit(&self) -> Option<SubstitutedCommit> {
        self.substitution.as_ref().map(|copy| SubstitutedCommit {
            branch: copy.branch.clone(),
            original_head: copy.original_head.clone(),
            effective_commit: self.commit.clone().filter(|_| self.skip.is_none()),
        })
    }

    pub fn own_branch(&self) -> Option<&str> {
        self.substitution
            .as_ref()
            .map(|copy| copy.branch.as_str())
            .or(match &self.source {
                Source::Branch { name } => Some(name.as_str()),
                _ => None,
            })
    }
}

/// A move of an own branch's older local copy to origin's commit (spec 008,
/// data-model.md "Replaced"): planned by the rebase phase's selection, done
/// before the branch is rebased or merged. A branch a worktree has checked out
/// moves only with `--in-worktree`, together with that worktree's files (spec
/// 011, FR-004).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Replaced {
    /// The local branch's commit before the move (`replacedLocal`).
    pub local: String,
    /// Origin's commit the branch was moved to.
    pub origin: String,
    /// The absolute path of the worktree whose files move with the branch
    /// (spec 011, FR-004); `None` for a branch no worktree has checked out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktree: Option<String>,
}

/// An older copy of origin's the run did not move (spec 011, data-model.md
/// "Held"): the build merges origin's commit, and the end block gives the
/// command that updates the branch and its worktree.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Held {
    /// The absolute path of the worktree that holds the branch; empty for a
    /// free branch whose move failed.
    pub worktree: String,
    /// Origin's commit the build merges and the update command names.
    pub origin: String,
    /// Why it was not moved.
    pub why: HeldWhy,
}

/// Why an older copy was not moved (spec 011, FR-005, FR-006).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum HeldWhy {
    /// Checked out in a worktree, and the run had no `--in-worktree` (or
    /// rebasing was off).
    CheckedOut,
    /// With `--in-worktree`: the worktree's tracked files have changes.
    Dirty,
    /// A worktree is rebasing it.
    Rebasing,
    /// A worktree is bisecting it.
    Bisecting,
    /// Taking origin's copy failed: git's first error line.
    MoveFailed(String),
}

/// What a real divergence of an own branch from origin's copy holds (spec
/// 008, FR-008): the commits only the local branch has.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Divergence {
    /// Up to five local-only commits, `<short7> <subject>`, newest first.
    pub local_only: Vec<String>,
    /// How many local-only commits are not in `local_only`.
    pub more: usize,
    /// Git's first error line when the commits could not be compared;
    /// `local_only` is then empty.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// The worktree that has the branch checked out, for the "take origin's
    /// copy" command.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktree: Option<String>,
    /// Origin's commit compared with, for the two commands (spec 011); empty
    /// in a run state written before it.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub origin: String,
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

/// Why a failure points at no patch.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Unattributed {
    /// The step passes on the tree the failure happened on, or the first
    /// merged patch, where it was found, passes alone.
    NotReproduced,
    /// No merge shows the failure and no merged patch touches a file it names.
    NoPatchNamed,
    /// Neither of the two, or several of them at once.
    Unclear,
}

impl Unattributed {
    /// The reason as the report, a stop and its agent prompt give it.
    pub fn words(self) -> &'static str {
        match self {
            Unattributed::NotReproduced => "the failure did not reproduce",
            Unattributed::NoPatchNamed => "no merge shows the failure and no merged patch touches a file it names",
            Unattributed::Unclear => "it could not be worked out which patch the failure belongs to",
        }
    }
}

/// Why `attribution` is empty, in words; `None` when it names a patch. A state
/// without a reason is from before spec 016, which only looked at the files the
/// patches touch.
pub fn unattributed_words(attribution: &[Attribution], why: Option<Unattributed>) -> Option<&'static str> {
    attribution
        .is_empty()
        .then(|| why.map_or("no merged patch touches a file the failure names", Unattributed::words))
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
    /// Why `attribution` is empty (spec 016).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unattributed: Option<Unattributed>,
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
    /// Why `attribution` is empty (spec 016).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unattributed: Option<Unattributed>,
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
    /// Not pushed: the agent's fixes on the branch are not accepted (spec
    /// 013, FR-012). Not a refusal, and `continue` does not offer it again.
    Held,
}

/// The agent's fix commits on a rebased own branch that are not pushed yet,
/// this run's and earlier runs' (spec 013, FR-012a), and whether they are
/// accepted.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Review {
    /// Full ids of the fix commits on the branch, oldest first.
    pub fixes: Vec<String>,
    /// Accepted by naming, a yes, or `--accept-fixes` (FR-016).
    pub accepted: bool,
    /// The commit before the first fix, which reject commands reset or rebase to.
    pub base: String,
    /// Every commit after `base` is a fix: the reject is `reset --keep` or
    /// `branch -f`, else `rebase -i` (FR-015).
    pub newest: bool,
    /// Absolute path of the worktree that has the branch checked out, for `git -C`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktree: Option<String>,
}

/// What became of the build branch's push at the end of a build (spec 013,
/// research R6).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BranchPush {
    /// The push went through.
    pub pushed: bool,
    /// The build branch tip that was pushed.
    pub tip: String,
    /// Git's refusal or error line (`push::refusal_line`), when not pushed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// Absolute path of `<report>/push.log`, when not pushed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub log: Option<String>,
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
    /// The branch was moved to origin's copy before this result (spec 008).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replaced: Option<Replaced>,
    /// `true`: an older copy of origin's that was not moved (a worktree has
    /// it checked out, rebases or bisects it, its tracked files have changes
    /// under `--in-worktree`, or the move failed); `reason` says why (spec
    /// 008), `held` where and why (spec 011).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stale: Option<bool>,
    /// With `diverged`: the local-only commits and how to resolve it (spec 008).
    /// Kept apart from `worktree`, which `status` reads as "in worktree".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub divergence: Option<Divergence>,
    /// With `stale`: where the older copy is held and why (spec 011), for the
    /// end block; `reason` keeps its self-contained text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub held: Option<Held>,
    /// The agent fixes on the branch that are not pushed yet, this run's and
    /// earlier runs' (spec 013, FR-012a), and whether they are accepted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review: Option<Review>,
}

impl Review {
    /// Its fixes wait for review: there are some, and nobody accepted them.
    pub fn unaccepted(&self) -> bool {
        !self.accepted && !self.fixes.is_empty()
    }
}

impl RebaseResult {
    /// The agent fixes on the branch that nobody accepted yet, when it has
    /// any (spec 013, FR-012).
    pub fn unaccepted_fixes(&self) -> Option<&[String]> {
        self.review
            .as_ref()
            .filter(|v| v.unaccepted())
            .map(|v| v.fixes.as_slice())
    }

    /// A rebase whose push is due: rebased now or earlier, and not pushed,
    /// held or refused yet.
    pub fn push_due(&self) -> bool {
        (self.outcome == RebaseOutcome::Rebased || self.pending == Some(true))
            && self.to.is_some()
            && self.push.is_none()
    }

    /// The branch waits for a push with this result's tip: rebased now or
    /// earlier, with a tip to push (due, held or refused). A branch that
    /// kept fixes without such a rebase waits for its next one.
    pub fn waits_for_push(&self) -> bool {
        (self.outcome == RebaseOutcome::Rebased || self.pending == Some(true)) && self.to.is_some()
    }

    /// Agent fixes on the branch wait for review: unaccepted, not pushed.
    pub fn fixes_to_review(&self) -> bool {
        self.unaccepted_fixes().is_some() && self.push != Some(PushOutcome::Pushed)
    }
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
    /// The move to origin's copy this target was planned with (spec 008);
    /// once the targets are saved, the move has happened.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replaced: Option<Replaced>,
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
    /// The run was started with `--accept-fixes` (spec 013, FR-017);
    /// `continue` keeps it, as it keeps `push`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub accept_fixes: bool,
    /// What became of the build branch's push in `finish` (spec 013, research R6).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch_push: Option<BranchPush>,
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
            accept_fixes: false,
            branch_push: None,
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
                tracked: None,
                pin: None,
            },
            Phase::Verify {
                step: Some("test".into()),
                attempts: 1,
            },
        );
        run.report_dir = "/dir/reports/20261130-100000".into();
        run.plan.push(PlannedPatch {
            substitution: None,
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
            older: None,
            replaced: None,
            held: None,
            divergence: None,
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
            unattributed: None,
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
        assert!(raw["stop_failure"].get("unattributed").is_none());
        for key in ["startedAt", "reportDir", "stopFailure", "harnessUsage", "kind"] {
            assert!(raw.get(key).is_none(), "{key}");
        }
    }

    #[test]
    fn why_nothing_was_attributed_is_kept_and_a_state_without_it_loads() {
        let s = Scratch::new("unattributed");
        let mut run = sample();
        run.fixes.push(Fix {
            step: "test".into(),
            commit: "f".repeat(40),
            by: FixBy::Agent,
            files: vec!["src/a.ts".into()],
            log: None,
            acceptance: None,
            attribution: Some(Vec::new()),
            unattributed: None,
        });
        // Without a reason the file is as an older debaser wrote it.
        save_run(&s.0, &run).unwrap();
        assert!(
            !std::fs::read_to_string(s.0.join("run.json"))
                .unwrap()
                .contains("unattributed")
        );
        let old = load_run(&s.0).unwrap().unwrap();
        assert_eq!(old.fixes[0].unattributed, None);
        assert_eq!(old.stop_failure.unwrap().unattributed, None);
        for (reason, name) in [
            (Unattributed::NotReproduced, "not-reproduced"),
            (Unattributed::NoPatchNamed, "no-patch-named"),
            (Unattributed::Unclear, "unclear"),
        ] {
            run.fixes[0].unattributed = Some(reason);
            run.stop_failure.as_mut().unwrap().unattributed = Some(reason);
            save_run(&s.0, &run).unwrap();
            let raw: Value = serde_json::from_str(&std::fs::read_to_string(s.0.join("run.json")).unwrap()).unwrap();
            assert_eq!(raw["fixes"][0]["unattributed"], json!(name));
            assert_eq!(raw["stop_failure"]["unattributed"], json!(name));
            assert_eq!(load_run(&s.0).unwrap(), Some(run.clone()));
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
            replaced: None,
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

    /// Spec 008: the older-copy fields are optional, absent when unset, and
    /// snake_case in `run.json` like every other key.
    #[test]
    fn older_copy_fields_are_optional_and_snake_case_and_a_run_without_them_is_unchanged() {
        // Values written before spec 008 read back and write out byte for byte as before.
        let result = json!({
            "patch": "mine", "branch": "mine", "from": "a", "to": null, "lease": "b",
            "outcome": "skipped", "reason": "x", "diverged": true, "push": null,
        });
        let target = json!({
            "patch": "mine", "branch": "mine", "from": "a", "lease": "b", "local": "c", "conflicts": false,
        });
        let planned = json!({
            "source": { "kind": "branch", "name": "mine" }, "display": "mine", "description": "d",
            "commit": "a", "ref": "refs/heads/mine", "pr_link": null, "skip": null,
        });
        let r: RebaseResult = serde_json::from_value(result.clone()).unwrap();
        let t: RebaseTarget = serde_json::from_value(target.clone()).unwrap();
        let p: PlannedPatch = serde_json::from_value(planned.clone()).unwrap();
        assert_eq!((&r.replaced, r.stale, &r.divergence), (&None, None, &None));
        assert_eq!((&t.replaced, &p.older, &p.replaced), (&None, &None, &None));
        assert_eq!(serde_json::to_value(&r).unwrap(), result);
        assert_eq!(serde_json::to_value(&t).unwrap(), target);
        assert_eq!(serde_json::to_value(&p).unwrap(), planned);
        // With them: snake_case keys that round-trip through run.json.
        let replaced = Replaced {
            local: "1".repeat(40),
            origin: "2".repeat(40),
            worktree: None,
        };
        let mut moved = r.clone();
        moved.replaced = Some(replaced.clone());
        moved.stale = Some(true);
        moved.divergence = Some(Divergence {
            local_only: vec!["4c5d6e7 Fix the jump".into()],
            more: 2,
            error: Some("fatal: bad revision".into()),
            worktree: None,
            origin: String::new(),
        });
        let raw = serde_json::to_value(&moved).unwrap();
        assert_eq!(
            raw["replaced"],
            json!({ "local": "1".repeat(40), "origin": "2".repeat(40) })
        );
        assert_eq!(raw["stale"], json!(true));
        assert_eq!(
            raw["divergence"],
            json!({ "local_only": ["4c5d6e7 Fix the jump"], "more": 2, "error": "fatal: bad revision" })
        );
        let mut t = t;
        t.replaced = Some(replaced.clone());
        let mut p = p;
        p.older = Some("1".repeat(40));
        p.replaced = Some(replaced.clone());
        assert_eq!(
            serde_json::to_value(&t).unwrap()["replaced"]["origin"],
            json!("2".repeat(40))
        );
        assert_eq!(serde_json::to_value(&p).unwrap()["older"], json!("1".repeat(40)));
        let s = Scratch::new("older-copy");
        let mut run = sample();
        run.plan[0] = p;
        run.phase = Phase::Rebase {
            targets: vec![t],
            cursor: 0,
            stop: None,
        };
        run.rebased = Some(vec![moved]);
        save_run(&s.0, &run).unwrap();
        assert_eq!(load_run(&s.0).unwrap(), Some(run));
    }

    /// Spec 011: the fields for older copies held in worktrees and for the end
    /// block are optional; a run.json written by 0.2.1 loads, and a value
    /// without them writes out byte for byte as before.
    #[test]
    fn held_and_divergence_fields_are_optional_kebab_case_and_round_trip() {
        let result = json!({
            "patch": "mine", "branch": "mine", "from": "a", "to": null, "lease": "b",
            "outcome": "skipped", "reason": "x", "push": null, "stale": true,
            "replaced": { "local": "c", "origin": "d" },
            "divergence": { "local_only": ["4c5d6e7 Fix"], "more": 0, "worktree": "/w" },
        });
        let planned = json!({
            "source": { "kind": "branch", "name": "mine" }, "display": "mine", "description": "d",
            "commit": "a", "ref": "refs/heads/mine", "pr_link": null, "skip": null, "older": "c",
        });
        let r: RebaseResult = serde_json::from_value(result.clone()).unwrap();
        let p: PlannedPatch = serde_json::from_value(planned.clone()).unwrap();
        assert_eq!((&r.held, &p.held, &p.divergence), (&None, &None, &None));
        assert_eq!(r.replaced.as_ref().unwrap().worktree, None);
        assert_eq!(r.divergence.as_ref().unwrap().origin, "");
        assert_eq!(serde_json::to_value(&r).unwrap(), result);
        assert_eq!(serde_json::to_value(&p).unwrap(), planned);
        // With them: kebab-case reasons, the move's worktree, origin's commit of a divergence.
        let cases = [
            (HeldWhy::CheckedOut, json!("checked-out")),
            (HeldWhy::Dirty, json!("dirty")),
            (HeldWhy::Rebasing, json!("rebasing")),
            (HeldWhy::Bisecting, json!("bisecting")),
            (
                HeldWhy::MoveFailed("fatal: cannot lock ref".into()),
                json!({ "move-failed": "fatal: cannot lock ref" }),
            ),
        ];
        for (why, want) in cases {
            assert_eq!(serde_json::to_value(&why).unwrap(), want);
            assert_eq!(serde_json::from_value::<HeldWhy>(want).unwrap(), why);
        }
        let held = Held {
            worktree: "/w".into(),
            origin: "2".repeat(40),
            why: HeldWhy::Dirty,
        };
        let mut r = r;
        r.held = Some(held.clone());
        r.replaced.as_mut().unwrap().worktree = Some("/w".into());
        r.divergence.as_mut().unwrap().origin = "2".repeat(40);
        let raw = serde_json::to_value(&r).unwrap();
        assert_eq!(
            raw["held"],
            json!({ "worktree": "/w", "origin": "2".repeat(40), "why": "dirty" })
        );
        assert_eq!(raw["replaced"]["worktree"], json!("/w"));
        assert_eq!(raw["divergence"]["origin"], json!("2".repeat(40)));
        let mut p = p;
        p.held = Some(held);
        p.divergence = r.divergence.clone();
        let s = Scratch::new("held");
        let mut run = sample();
        run.plan[0] = p;
        run.rebased = Some(vec![r]);
        save_run(&s.0, &run).unwrap();
        assert_eq!(load_run(&s.0).unwrap(), Some(run));
    }

    /// Spec 014: `upstream.tracked` and `upstream.pin` are written only when
    /// pinned, so an unpinned run.json keeps its bytes; a pinned one round-trips.
    #[test]
    fn the_upstream_pin_fields_are_optional_and_round_trip() {
        let s = Scratch::new("pin-absent");
        save_run(&s.0, &sample()).unwrap();
        let text = std::fs::read_to_string(s.0.join("run.json")).unwrap();
        let raw: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(
            raw["upstream"],
            json!({ "ref": "refs/remotes/upstream/main", "tip": "c".repeat(40) })
        );
        let loaded = load_run(&s.0).unwrap().unwrap();
        save_run(&s.0, &loaded).unwrap();
        assert_eq!(std::fs::read_to_string(s.0.join("run.json")).unwrap(), text);
        let mut pinned = sample();
        pinned.upstream = UpstreamTip {
            r#ref: "refs/debaser/upstream_pin".into(),
            tip: "c".repeat(40),
            tracked: Some("e".repeat(40)),
            pin: Some(UpstreamPin {
                commit: "c".repeat(40),
                tag: Some("v1.2.3".into()),
            }),
        };
        save_run(&s.0, &pinned).unwrap();
        assert_eq!(load_run(&s.0).unwrap().unwrap(), pinned);
    }

    /// Spec 013: the fields for agent fixes, `--accept-fixes` and the build
    /// branch's push are optional; a run.json written by 0.2.x loads, and a
    /// value without them writes out byte for byte as before.
    #[test]
    fn review_accept_fixes_and_branch_push_are_optional_and_round_trip() {
        let result = json!({
            "patch": "mine", "branch": "mine", "from": "a", "to": "b", "lease": "c",
            "outcome": "rebased", "fixes": ["d"], "push": null,
        });
        let r: RebaseResult = serde_json::from_value(result.clone()).unwrap();
        assert_eq!(r.review, None);
        assert_eq!(serde_json::to_value(&r).unwrap(), result);
        // A run.json of 0.2.x: no new keys; it loads with neither set.
        let s = Scratch::new("review-absent");
        save_run(&s.0, &sample()).unwrap();
        let text = std::fs::read_to_string(s.0.join("run.json")).unwrap();
        let raw: Value = serde_json::from_str(&text).unwrap();
        assert!(raw.get("accept_fixes").is_none() && raw.get("branch_push").is_none());
        let loaded = load_run(&s.0).unwrap().unwrap();
        assert_eq!((loaded.accept_fixes, &loaded.branch_push), (false, &None));
        assert_eq!(
            serde_json::to_string_pretty(&loaded).unwrap(),
            serde_json::to_string_pretty(&sample()).unwrap()
        );
        // With them: snake_case keys that round-trip, and "held" as a push outcome.
        let mut held = r.clone();
        held.push = Some(PushOutcome::Held);
        held.review = Some(Review {
            fixes: vec!["d".repeat(40)],
            accepted: false,
            base: "e".repeat(40),
            newest: true,
            worktree: Some("/w".into()),
        });
        let raw = serde_json::to_value(&held).unwrap();
        assert_eq!(raw["push"], json!("held"));
        assert_eq!(
            raw["review"],
            json!({ "fixes": ["d".repeat(40)], "accepted": false, "base": "e".repeat(40), "newest": true, "worktree": "/w" })
        );
        assert_eq!(
            serde_json::from_value::<PushOutcome>(json!("held")).unwrap(),
            PushOutcome::Held
        );
        let mut run = sample();
        run.accept_fixes = true;
        run.branch_push = Some(BranchPush {
            pushed: false,
            tip: "f".repeat(40),
            reason: Some("fatal: Could not read from remote repository.".into()),
            log: Some("/r/push.log".into()),
        });
        run.rebased = Some(vec![held]);
        let s = Scratch::new("review");
        save_run(&s.0, &run).unwrap();
        let raw: Value = serde_json::from_str(&std::fs::read_to_string(s.0.join("run.json")).unwrap()).unwrap();
        assert_eq!(raw["accept_fixes"], json!(true));
        assert_eq!(raw["branch_push"]["pushed"], json!(false));
        assert_eq!(raw["branch_push"]["log"], json!("/r/push.log"));
        assert_eq!(load_run(&s.0).unwrap(), Some(run));
        let pushed = BranchPush {
            pushed: true,
            tip: "f".repeat(40),
            reason: None,
            log: None,
        };
        assert_eq!(
            serde_json::to_value(&pushed).unwrap(),
            json!({ "pushed": true, "tip": "f".repeat(40) })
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
