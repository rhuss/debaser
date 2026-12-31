//! What the live view shows, built from a run's events by a pure reducer (port
//! of `src/live/state.ts`), plus what a run as known so far means for its view:
//! its stages, its planned timing keys and estimate, and the events that
//! rebuild a stopped run's view for `continue`.

use std::collections::BTreeMap;

use crate::core::patchlist::PatchList;
use crate::core::runstate::{
    AcceptanceOutcome, Divergence, FixBy, HarnessTask, HarnessUse, HeldWhy, Phase, RebaseOutcome, RebaseResult,
    RebaseTarget, RunState,
};
use crate::core::text::{js_round, js_trim};
use crate::live::events::{
    AttributePhase, BeginCommand, HarnessState, ItemState, Links, RetryWhy, RunEvent, Stage, StageState, Upstream,
};
use crate::live::term::Tone;
use crate::plugins::harness::{HarnessKind, Usage};
use crate::plugins::sources::parse::display;
use crate::rebase::origin_copy::live_detail;
use crate::run::ending::Ending;
use crate::run::stop_view::StopView;
use crate::timings::{self, Command, Estimate, History};

/// A stage's state in the view.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StageStatus {
    Pending,
    Running,
    Done,
}

/// One stage of the view.
#[derive(Debug, Clone, PartialEq)]
pub struct StageView {
    pub name: Stage,
    pub state: StageStatus,
    /// Time of its finished stretches; a running stage adds the time since `started_ms`.
    pub ms: u64,
    pub started_ms: Option<u64>,
    pub summary: Option<String>,
}

/// An item's state in the view.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ItemStatus {
    Pending,
    Running,
    Done,
    Failed,
    Skipped,
}

impl ItemStatus {
    /// The state's name, as 0.1.2 spelled it (the card's fallback outcome).
    pub fn as_str(self) -> &'static str {
        match self {
            ItemStatus::Pending => "pending",
            ItemStatus::Running => "running",
            ItemStatus::Done => "done",
            ItemStatus::Failed => "failed",
            ItemStatus::Skipped => "skipped",
        }
    }
}

/// One harness call of an item, once it ended.
#[derive(Debug, Clone, PartialEq)]
pub struct Try {
    pub attempt: u32,
    pub ok: bool,
    pub reason: Option<String>,
    pub usage: Option<Usage>,
}

/// Why an item ran again, and what it said.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ItemRetry {
    pub why: RetryWhy,
    pub detail: String,
}

/// The harness call running for an item.
#[derive(Debug, Clone, PartialEq)]
pub struct RunningCall {
    pub attempt: u32,
    pub limit: u32,
    pub files: Vec<String>,
    pub started_ms: u64,
    /// What the call added to the estimate.
    pub added_ms: f64,
}

/// One item of a stage (a patch, a step, a branch).
#[derive(Debug, Clone, PartialEq)]
pub struct ItemView {
    pub id: String,
    pub state: ItemStatus,
    pub outcome: Option<String>,
    pub detail: Option<String>,
    /// When it started running, for its clock; its time once it ended.
    pub started_ms: Option<u64>,
    pub ms: Option<u64>,
    /// Summed over its harness calls; `None` while none named any.
    pub tokens: Option<Usage>,
    pub tries: Vec<Try>,
    /// The files its harness calls named, kept after they end.
    pub files: Vec<String>,
    pub retries: Vec<ItemRetry>,
    pub harness: Option<RunningCall>,
}

/// The harness calls of the run.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct HarnessTotals {
    pub calls: u32,
    pub running: u32,
    pub input: f64,
    pub output: f64,
    /// Finished calls whose tokens are unknown.
    pub unknown: u32,
    pub median_ms: Option<f64>,
    /// What the running calls add to the estimate.
    pub added_ms: f64,
}

/// Retries by why.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RetriesBy {
    pub flaky: u32,
    pub harness: u32,
    pub upstream: u32,
}

impl RetriesBy {
    pub fn get(&self, why: RetryWhy) -> u32 {
        match why {
            RetryWhy::Flaky => self.flaky,
            RetryWhy::Harness => self.harness,
            RetryWhy::Upstream => self.upstream,
        }
    }

    fn bump(&mut self, why: RetryWhy) {
        match why {
            RetryWhy::Flaky => self.flaky += 1,
            RetryWhy::Harness => self.harness += 1,
            RetryWhy::Upstream => self.upstream += 1,
        }
    }
}

/// The run's active time before `since_ms`, when this invocation started counting.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LiveClock {
    pub active_ms: u64,
    pub since_ms: Option<u64>,
}

/// How the run ended: the `End` event's fields.
#[derive(Debug, Clone, PartialEq)]
pub struct Ended {
    pub ok: bool,
    pub code: i32,
    pub headline: String,
    pub lines: Vec<String>,
    pub report: Option<String>,
    pub active_ms: Option<u64>,
    /// A finished run's short ending (spec 013).
    pub ending: Option<Ending>,
    pub handoffs: Option<u32>,
    pub artifact: Option<String>,
    /// The stop the run ended at (spec 007).
    pub stop: Option<Box<StopView>>,
}

/// What the live view shows.
#[derive(Debug, Clone, PartialEq)]
pub struct LiveState {
    pub command: Option<BeginCommand>,
    /// Whether the run rewrites own branches: a rebase kind, even continued.
    pub rebase_run: bool,
    pub branch: String,
    pub upstream: Upstream,
    pub harness_kind: Option<HarnessKind>,
    pub links: Links,
    /// Item ids by kind, for their color (spec 013, FR-020); merged from the
    /// events like `links`.
    pub tones: BTreeMap<String, Tone>,
    pub stages: Vec<StageView>,
    pub items: BTreeMap<Stage, Vec<ItemView>>,
    pub harness: HarnessTotals,
    pub retries: u32,
    pub retries_by: RetriesBy,
    /// The latest harness activity or output line.
    pub activity: Option<String>,
    /// The last 500 lines of output; `log_open` while the last one has no newline yet.
    pub log: Vec<String>,
    pub log_open: bool,
    /// The run's estimate as it last sent it, and with the running harness calls added.
    pub base: Estimate,
    pub estimate: Estimate,
    pub clock: LiveClock,
    pub ended: Option<Ended>,
}

const LOG_LINES: usize = 500;

impl Default for LiveState {
    fn default() -> LiveState {
        initial()
    }
}

/// The state before any event.
pub fn initial() -> LiveState {
    LiveState {
        command: None,
        rebase_run: false,
        branch: String::new(),
        upstream: Upstream {
            name: String::new(),
            tip: String::new(),
            new_commits: 0,
        },
        harness_kind: None,
        links: Links::new(),
        tones: BTreeMap::new(),
        stages: Vec::new(),
        items: BTreeMap::new(),
        harness: HarnessTotals::default(),
        retries: 0,
        retries_by: RetriesBy::default(),
        activity: None,
        log: Vec::new(),
        log_open: false,
        base: Estimate::default(),
        estimate: Estimate::default(),
        clock: LiveClock::default(),
        ended: None,
    }
}

/// The item `id` of `stage`, if the view has it.
pub fn item<'a>(s: &'a LiveState, stage: Stage, id: &str) -> Option<&'a ItemView> {
    s.items.get(&stage)?.iter().find(|i| i.id == id)
}

fn pending(id: &str) -> ItemView {
    ItemView {
        id: id.to_string(),
        state: ItemStatus::Pending,
        outcome: None,
        detail: None,
        started_ms: None,
        ms: None,
        tokens: None,
        tries: Vec::new(),
        files: Vec::new(),
        retries: Vec::new(),
        harness: None,
    }
}

fn stage_of(s: &mut LiveState, name: Stage) -> &mut StageView {
    let at = match s.stages.iter().position(|st| st.name == name) {
        Some(at) => at,
        None => {
            s.stages.push(StageView {
                name,
                state: StageStatus::Pending,
                ms: 0,
                started_ms: None,
                summary: None,
            });
            s.stages.len() - 1
        }
    };
    &mut s.stages[at]
}

/// The item, added at the end of its stage when the start didn't announce it.
fn item_of<'a>(s: &'a mut LiveState, stage: Stage, id: &str) -> &'a mut ItemView {
    stage_of(s, stage);
    let list = s.items.entry(stage).or_default();
    let at = match list.iter().position(|i| i.id == id) {
        Some(at) => at,
        None => {
            list.push(pending(id));
            list.len() - 1
        }
    };
    &mut list[at]
}

fn estimated(s: &LiveState) -> Estimate {
    let base = &s.base;
    let added = s.harness.added_ms;
    match base.total_ms {
        Some(total) if added != 0.0 && !added.is_nan() => Estimate {
            total_ms: Some(total + added),
            left_ms: Some(base.left_ms.unwrap_or(0.0) + added),
            ..base.clone()
        },
        _ => base.clone(),
    }
}

fn append_log(s: &mut LiveState, text: &str) {
    if text.is_empty() {
        return;
    }
    let mut parts: Vec<&str> = text.split('\n').collect();
    let rest = parts.pop().unwrap_or("");
    let touched = parts.len() + 1;
    for (i, part) in parts.iter().enumerate() {
        match s.log.last_mut() {
            Some(last) if i == 0 && s.log_open => last.push_str(part),
            _ => s.log.push(part.to_string()),
        }
    }
    let was_open = s.log_open;
    match s.log.last_mut() {
        Some(last) if parts.is_empty() && was_open => last.push_str(rest),
        _ if !rest.is_empty() => s.log.push(rest.to_string()),
        _ => {}
    }
    s.log_open = !rest.is_empty() || (parts.is_empty() && was_open);
    let from = s.log.len().saturating_sub(touched);
    if let Some(line) = s.log[from..].iter().rev().find(|l| !js_trim(l).is_empty()) {
        s.activity = Some(line.clone());
    }
    if s.log.len() > LOG_LINES {
        let extra = s.log.len() - LOG_LINES;
        s.log.drain(..extra);
    }
}

/// The state after `event`, at `now_ms`; `state` itself is left as it was.
pub fn apply(state: &LiveState, event: &RunEvent, now_ms: u64) -> LiveState {
    let mut next = state.clone();
    match event {
        RunEvent::Begin {
            command,
            rebase_run,
            branch,
            upstream,
            stages,
            items,
            estimate,
            links,
            tones,
            harness,
            harness_median_ms,
            elapsed_ms,
        } => {
            let mut fresh = initial();
            fresh.tones = tones.clone();
            fresh.command = Some(*command);
            fresh.rebase_run = *rebase_run;
            fresh.branch = branch.clone();
            fresh.upstream = upstream.clone();
            fresh.harness_kind = *harness;
            fresh.links = links.clone();
            for name in stages {
                stage_of(&mut fresh, *name);
            }
            for (stage, ids) in items {
                for id in ids {
                    item_of(&mut fresh, *stage, id);
                }
            }
            fresh.harness.median_ms = *harness_median_ms;
            fresh.base = estimate.clone();
            fresh.estimate = estimate.clone();
            fresh.clock = LiveClock {
                active_ms: *elapsed_ms,
                since_ms: Some(now_ms),
            };
            fresh
        }
        RunEvent::Stage {
            stage,
            state,
            summary,
            upstream,
            ms,
            links,
            tones,
        } => {
            let st = stage_of(&mut next, *stage);
            match state {
                StageState::Start => {
                    if st.state != StageStatus::Running {
                        st.started_ms = Some(now_ms);
                    }
                    st.state = StageStatus::Running;
                }
                StageState::Done => {
                    st.ms = ms.unwrap_or_else(|| st.ms + st.started_ms.map_or(0, |at| now_ms.saturating_sub(at)));
                    st.state = StageStatus::Done;
                    st.started_ms = None;
                    if summary.is_some() {
                        st.summary = summary.clone();
                    }
                }
            }
            if let Some(upstream) = upstream {
                next.upstream = upstream.clone();
            }
            if let Some(links) = links {
                next.links.extend(links.iter().map(|(k, v)| (k.clone(), v.clone())));
            }
            if let Some(tones) = tones {
                next.tones.extend(tones.iter().map(|(k, v)| (k.clone(), *v)));
            }
            next
        }
        RunEvent::Item {
            stage,
            id,
            state,
            outcome,
            detail,
            ms,
        } => {
            let it = item_of(&mut next, *stage, id);
            match state {
                ItemState::Start => {
                    it.state = ItemStatus::Running;
                    it.started_ms = Some(now_ms);
                    it.ms = None;
                    it.outcome = None;
                    it.detail = None;
                }
                _ => {
                    it.state = match state {
                        ItemState::Done => ItemStatus::Done,
                        ItemState::Failed => ItemStatus::Failed,
                        _ => ItemStatus::Skipped,
                    };
                    it.ms = ms.or_else(|| it.started_ms.map(|at| now_ms.saturating_sub(at)));
                    it.outcome = outcome.clone();
                    it.detail = detail.clone();
                }
            }
            next
        }
        RunEvent::Retry { stage, id, why, detail } => {
            next.retries += 1;
            next.retries_by.bump(*why);
            item_of(&mut next, *stage, id).retries.push(ItemRetry {
                why: *why,
                detail: detail.clone(),
            });
            next
        }
        RunEvent::Harness {
            state,
            stage,
            id,
            attempt,
            limit,
            files,
            text,
            usage,
            ok,
            reason,
        } => {
            if *state == HarnessState::Activity {
                item_of(&mut next, *stage, id);
                if let Some(text) = text.as_ref().filter(|t| !t.is_empty()) {
                    next.activity = Some(text.clone());
                }
                return next;
            }
            // Rebase items are timed with their harness calls inside them, so
            // their estimates already hold the calls.
            let added_ms = if next.base.total_ms.is_some() && *stage != Stage::Rebase {
                next.harness.median_ms.unwrap_or(0.0)
            } else {
                0.0
            };
            let it = item_of(&mut next, *stage, id);
            for file in files.iter().flatten() {
                if !it.files.contains(file) {
                    it.files.push(file.clone());
                }
            }
            if *state == HarnessState::Start {
                it.harness = Some(RunningCall {
                    attempt: *attempt,
                    limit: *limit,
                    files: files.clone().unwrap_or_default(),
                    started_ms: now_ms,
                    added_ms,
                });
                let h = &mut next.harness;
                h.calls += 1;
                h.running += 1;
                h.added_ms += added_ms;
            } else {
                let removed = it.harness.take().map_or(0.0, |c| c.added_ms);
                it.tries.push(Try {
                    attempt: *attempt,
                    ok: ok.unwrap_or(false),
                    reason: reason.clone(),
                    usage: *usage,
                });
                if let Some(u) = usage {
                    let t = it.tokens.get_or_insert_with(Usage::default);
                    t.input += u.input;
                    t.output += u.output;
                }
                let h = &mut next.harness;
                h.running = h.running.saturating_sub(1);
                h.added_ms -= removed;
                match usage {
                    Some(u) => {
                        h.input += u.input;
                        h.output += u.output;
                    }
                    None => h.unknown += 1,
                }
            }
            next.estimate = estimated(&next);
            next
        }
        RunEvent::Log { text } => {
            append_log(&mut next, text);
            next
        }
        RunEvent::Estimate { estimate } => {
            next.base = estimate.clone();
            next.estimate = estimated(&next);
            next
        }
        RunEvent::AttributeProgress {
            step,
            phase,
            patch,
            other,
            index,
            total,
        } => {
            let st = stage_of(&mut next, Stage::Attribute);
            let patch = patch.as_deref().unwrap_or_default();
            let other = other.as_deref().unwrap_or_default();
            let place = match (index, total) {
                (Some(index), Some(total)) => format!(" {index} of {total}"),
                _ => String::new(),
            };
            st.summary = Some(match phase {
                Some(AttributePhase::Reproduce) => format!("{step}: reproducing"),
                Some(AttributePhase::Search) => format!("{step}: merge{place} · {patch}"),
                Some(AttributePhase::Alone) => format!("{step}: {patch} alone"),
                Some(AttributePhase::Pair) => format!("{step}: pair{place} · {patch} + {other}"),
                None => format!("working out which patches the {step} fix answered"),
            });
            next
        }
        RunEvent::End {
            ok,
            code,
            headline,
            lines,
            report,
            active_ms,
            ending,
            handoffs,
            artifact,
            stop,
        } => {
            next.ended = Some(Ended {
                ok: *ok,
                code: *code,
                headline: headline.clone(),
                lines: lines.clone(),
                report: report.clone(),
                active_ms: *active_ms,
                ending: ending.clone(),
                handoffs: *handoffs,
                artifact: artifact.clone(),
                stop: stop.clone(),
            });
            next
        }
    }
}

/// What the run as known so far, beyond its state, means for its estimate:
/// the branches a build's rebase phase is rebasing and items it will skip, and
/// what the effective recipe adds: whether it has an after-build command, and
/// its install step, which runs only when the dependencies changed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Planning {
    pub rebasing: Vec<String>,
    pub skipped: Vec<String>,
    pub after_build: bool,
    pub install: Option<String>,
}

/// The rebase targets of a run in its rebase phase (0.1.2's `rebaseTargets`).
fn rebase_targets(run: &RunState) -> &[RebaseTarget] {
    match &run.phase {
        Phase::Rebase { targets, .. } => targets,
        _ => &[],
    }
}

/// The patches a build merges, with whether each has an acceptance check: the
/// fetched plan's, or the list's before the fetch.
fn planned(run: &RunState, list: &PatchList) -> Vec<(String, bool)> {
    if run.plan.is_empty() {
        list.patches
            .iter()
            .map(|p| (display(&p.source), p.acceptance.is_some()))
            .collect()
    } else {
        run.plan
            .iter()
            .filter(|p| p.skip.is_none())
            .map(|p| (p.display.clone(), p.acceptance.is_some()))
            .collect()
    }
}

/// The timing keys a run will have, done or not, for its estimate. `steps` are
/// the effective recipe's step names, in order.
pub fn planned_keys(
    run: &RunState,
    list: &PatchList,
    steps: &[String],
    history: &History,
    o: &Planning,
) -> Vec<String> {
    let command = run.command;
    let mut keys = vec!["fetch".to_string()];
    keys.extend(
        rebase_targets(run)
            .iter()
            .map(|t| t.branch.as_str())
            .chain(o.rebasing.iter().map(String::as_str))
            .map(|b| format!("rebase:{b}")),
    );
    if command == Command::Build {
        let patches = planned(run, list);
        keys.extend(patches.iter().map(|(name, _)| format!("merge:{name}")));
        // The install step runs only when the dependencies changed: planned when recent runs had it.
        let install = |step: &str| {
            history
                .runs
                .iter()
                .any(|r| r.command == command && r.items.contains_key(&format!("step:{step}")))
        };
        keys.extend(
            steps
                .iter()
                .filter(|step| o.install.as_deref() != Some(step.as_str()) || install(step))
                .map(|step| format!("step:{step}")),
        );
        keys.extend(
            run.timing
                .items
                .keys()
                .chain(run.timing.open.keys())
                .filter(|key| key.starts_with("step:") && key.contains(":upstream:"))
                .cloned(),
        );
        keys.extend(
            patches
                .iter()
                .filter(|(_, accept)| *accept)
                .map(|(name, _)| format!("accept:{name}")),
        );
        if o.after_build {
            keys.push("after-build".into());
        }
    }
    if run.push {
        keys.push("push".into());
    }
    if run.publish.as_ref().is_some_and(|p| p.requested) {
        keys.push("publish".into());
    }
    if run.timing.items.contains_key("attribute") || run.timing.open.contains_key("attribute") {
        keys.push("attribute".into());
    }
    keys.retain(|key| !o.skipped.contains(key));
    keys
}

/// The run's estimate now, with the conflict and fix calls it made: their time
/// is in no item.
pub fn live_estimate(run: &RunState, list: &PatchList, steps: &[String], history: &History, o: &Planning) -> Estimate {
    let t = &run.timing;
    let e = timings::estimate(
        history,
        run.command,
        &planned_keys(run, list, steps, history, o),
        &t.items,
        t.active_ms,
    );
    let Some(total) = e.total_ms else {
        return e;
    };
    let calls: i64 = run
        .harness
        .uses
        .iter()
        .filter(|u| !matches!(u.kind, HarnessTask::RebaseConflict | HarnessTask::RebaseCheck))
        .map(|u| js_round(u.seconds * 1000.0))
        .sum();
    let total_ms = total + calls as f64;
    Estimate {
        total_ms: Some(total_ms),
        left_ms: Some((total_ms - t.active_ms as f64).max(0.0)),
        ..e
    }
}

/// The stages a run goes through; `after_build` when the effective recipe has
/// an after-build command; `rebasing` by default when the run has rebase results.
pub fn stages_of(run: &RunState, after_build: bool, rebasing: Option<bool>) -> Vec<Stage> {
    let rebasing = rebasing.unwrap_or(run.rebased.is_some());
    let mut stages = vec![Stage::Fetch];
    if run.command == Command::Rebase {
        stages.push(Stage::Rebase);
    } else {
        if rebasing {
            stages.push(Stage::Rebase);
        }
        stages.extend([Stage::Merge, Stage::Verify, Stage::Accept]);
        if after_build {
            stages.push(Stage::AfterBuild);
        }
    }
    if run.push {
        stages.push(Stage::Push);
    }
    // Planned only when asked for; a publish confirmed at the terminal adds the stage when it starts.
    if run.publish.as_ref().is_some_and(|p| p.requested) {
        stages.push(Stage::Publish);
    }
    stages
}

const MERGE_OUTCOMES: [&str; 7] = [
    "merged",
    "replayed",
    "agent-resolved",
    "user-resolved",
    "skipped-merged",
    "skipped-contained",
    "already-contained",
];

fn skipped(outcome: &str) -> bool {
    matches!(outcome, "skipped-merged" | "skipped-contained" | "already-contained")
}

/// The short reason on the row of an older copy that was not moved (spec
/// 011, FR-009): no path, no command; `None` for one only checked out.
pub fn held_detail(why: &HeldWhy) -> Option<String> {
    match why {
        HeldWhy::CheckedOut => None,
        HeldWhy::Dirty => Some("uncommitted changes".into()),
        HeldWhy::Rebasing => Some("worktree is rebasing it".into()),
        HeldWhy::Bisecting => Some("worktree is bisecting it".into()),
        HeldWhy::MoveFailed(_) => Some("taking origin's copy failed".into()),
    }
}

/// The detail of a divergence's row (spec 011, FR-011): how many commits only
/// the local branch has, `None` when they could not be listed.
pub fn diverged_detail(d: &Divergence) -> Option<String> {
    d.error.is_none().then(|| (d.local_only.len() + d.more).to_string())
}

/// A rebase result as an item's end, with its time when it is known. A move
/// to origin's copy leads the detail (spec 008); an older copy that was not
/// moved and a real divergence have outcomes of their own (spec 011).
pub fn rebase_item(r: &RebaseResult, ms: Option<u64>) -> RunEvent {
    let reason = r.reason.clone().filter(|d| !d.is_empty());
    let (state, outcome, detail) = match r.outcome {
        RebaseOutcome::Rebased => (ItemState::Done, "rebased", None),
        RebaseOutcome::Current => (ItemState::Done, "current", reason),
        RebaseOutcome::Skipped if r.stale == Some(true) => (
            ItemState::Skipped,
            "older-copy",
            r.held.as_ref().and_then(|h| held_detail(&h.why)),
        ),
        RebaseOutcome::Skipped if r.diverged == Some(true) => (
            ItemState::Skipped,
            "diverged",
            r.divergence.as_ref().and_then(diverged_detail),
        ),
        RebaseOutcome::Skipped => (ItemState::Skipped, "left-alone", reason),
        // Not a failure of the run: the branch keeps its old tip and is merged as it is.
        RebaseOutcome::Failed => (ItemState::Skipped, "not-rebased", reason),
    };
    let detail = match &r.replaced {
        Some(moved) => Some(match detail {
            Some(reason) => format!("{}; {reason}", live_detail(moved)),
            None => live_detail(moved),
        }),
        None => detail,
    };
    RunEvent::Item {
        stage: Stage::Rebase,
        id: r.branch.clone(),
        state,
        outcome: Some(outcome.into()),
        detail,
        ms,
    }
}

/// The rebase stage's line once done: `2 rebased · 6 left alone · 1 kept as
/// it was`; older copies that were not moved and real divergences are counted
/// apart from the branches left alone (spec 011, FR-018).
pub fn rebase_summary(results: &[RebaseResult]) -> String {
    let count = |o: RebaseOutcome| results.iter().filter(|r| r.outcome == o).count();
    let skipped = |f: &dyn Fn(&RebaseResult) -> bool| {
        results
            .iter()
            .filter(|r| r.outcome == RebaseOutcome::Skipped && f(r))
            .count()
    };
    let older = skipped(&|r| r.stale == Some(true));
    let diverged = skipped(&|r| r.stale != Some(true) && r.diverged == Some(true));
    let parts = [
        (count(RebaseOutcome::Rebased), "rebased"),
        (count(RebaseOutcome::Current), "current"),
        (older, "older copy"),
        (diverged, "diverged"),
        (count(RebaseOutcome::Skipped) - older - diverged, "left alone"),
        (count(RebaseOutcome::Failed), "kept as it was"),
    ];
    let shown: Vec<String> = parts
        .iter()
        .filter(|(n, _)| *n > 0)
        .map(|(n, what)| {
            let what = if *n > 1 {
                what.replace("it was", "they were")
                    .replace("older copy", "older copies")
            } else {
                what.to_string()
            };
            format!("{n} {what}")
        })
        .collect();
    if shown.is_empty() {
        "nothing to rebase".into()
    } else {
        shown.join(" · ")
    }
}

/// A harness call's stage and item.
pub fn harness_item(u: &HarnessUse) -> (Stage, String) {
    let or_empty = |v: Option<&String>| v.cloned().unwrap_or_default();
    match u.kind {
        HarnessTask::RebaseConflict | HarnessTask::RebaseCheck => {
            (Stage::Rebase, or_empty(u.branch.as_ref().or(u.patch.as_ref())))
        }
        HarnessTask::Check => (Stage::Verify, or_empty(u.step.as_ref())),
        HarnessTask::Acceptance => (Stage::Accept, or_empty(u.patch.as_ref())),
        HarnessTask::Conflict => (Stage::Merge, or_empty(u.patch.as_ref())),
    }
}

/// A planned patch's fetch row with rebasing off, when the run moved its
/// branch to origin's copy, held an older copy or found a divergence; `None`
/// for every other patch.
pub fn fetch_row(p: &crate::core::runstate::PlannedPatch) -> Option<RunEvent> {
    let (outcome, detail) = if let Some(moved) = &p.replaced {
        ("fetched", Some(live_detail(moved)))
    } else if let Some(held) = &p.held {
        ("older-copy", held_detail(&held.why))
    } else if let Some(d) = &p.divergence {
        ("diverged", diverged_detail(d))
    } else {
        return None;
    };
    Some(RunEvent::Item {
        stage: Stage::Fetch,
        id: p.display.clone(),
        state: ItemState::Done,
        outcome: Some(outcome.into()),
        detail,
        ms: None,
    })
}

/// What [`from_run`] knows beyond the run and the patch list.
#[derive(Debug, Clone, Default)]
pub struct FromRun {
    pub history: Option<History>,
    /// The command the view shows; `continue` by default.
    pub command: Option<BeginCommand>,
    pub upstream: Option<Upstream>,
    pub links: Option<Links>,
    /// Patch displays by kind, for their color (spec 013).
    pub tones: Option<BTreeMap<String, Tone>>,
    /// Whether the effective recipe has an after-build command.
    pub after_build: bool,
    /// The effective recipe's install step, for the estimate.
    pub install: Option<String>,
    /// Which agent the harness runs, for its name in the view: by default
    /// (`None`) the patch list's harness kind, `Some(None)` for none.
    pub harness: Option<Option<HarnessKind>>,
}

fn stage_event(stage: Stage, state: StageState, summary: Option<String>, ms: Option<u64>) -> RunEvent {
    RunEvent::Stage {
        stage,
        state,
        summary,
        upstream: None,
        ms,
        links: None,
        tones: None,
    }
}

fn item_event(stage: Stage, id: &str, state: ItemState, outcome: Option<String>, ms: Option<u64>) -> RunEvent {
    RunEvent::Item {
        stage,
        id: id.to_string(),
        state,
        outcome,
        detail: None,
        ms,
    }
}

fn acceptance_name(r: AcceptanceOutcome) -> &'static str {
    match r {
        AcceptanceOutcome::Pass => "pass",
        AcceptanceOutcome::Fail => "fail",
        AcceptanceOutcome::Flaky => "flaky",
        AcceptanceOutcome::None => "none",
        AcceptanceOutcome::Skipped => "skipped",
        AcceptanceOutcome::Fixed => "fixed",
    }
}

/// The events that rebuild a stopped run's view for `continue`: what it did
/// before the stop, with the durations it recorded. `steps` are the effective
/// recipe's step names, in order.
pub fn from_run(run: &RunState, list: &PatchList, steps: &[String], o: &FromRun) -> Vec<RunEvent> {
    let empty = History::default();
    let history = o.history.as_ref().unwrap_or(&empty);
    let command = run.command;
    let items = &run.timing.items;
    let ms = |key: &str| items.get(key).copied();
    let stage_ms = |stage: &str| -> u64 {
        let prefix = format!("{stage}:");
        items
            .iter()
            .filter(|(k, _)| k.starts_with(&prefix))
            .map(|(_, v)| v)
            .sum()
    };
    let stages = stages_of(run, o.after_build, None);
    let targets = rebase_targets(run);
    let mut branches: Vec<String> = Vec::new();
    for b in run
        .rebased
        .iter()
        .flatten()
        .map(|r| &r.branch)
        .chain(targets.iter().map(|t| &t.branch))
    {
        if !branches.contains(b) {
            branches.push(b.clone());
        }
    }
    let checked: Vec<String> = run
        .plan
        .iter()
        .filter(|p| p.skip.is_none() && p.acceptance.is_some())
        .map(|p| p.display.clone())
        .collect();
    let limit = list
        .harness
        .as_ref()
        .and_then(|h| h.attempts)
        .map_or(3, |a| u32::try_from(a).unwrap_or(u32::MAX));
    let mut begin_items: BTreeMap<Stage, Vec<String>> = BTreeMap::new();
    if stages.contains(&Stage::Rebase) {
        begin_items.insert(Stage::Rebase, branches.clone());
    }
    if command == Command::Build {
        begin_items.insert(Stage::Merge, run.plan.iter().map(|p| p.display.clone()).collect());
        begin_items.insert(Stage::Verify, steps.to_vec());
        begin_items.insert(Stage::Accept, checked.clone());
    }
    let planning = Planning {
        after_build: o.after_build,
        install: o.install.clone(),
        ..Planning::default()
    };
    let harness = match o.harness {
        Some(kind) => kind,
        None => list
            .harness
            .as_ref()
            .and_then(|h| h.command.kind.as_deref())
            .and_then(HarnessKind::from_name),
    };
    let mut events = vec![
        RunEvent::Begin {
            command: o.command.unwrap_or(BeginCommand::Continue),
            rebase_run: command == Command::Rebase,
            branch: list.branch.clone(),
            upstream: o.upstream.clone().unwrap_or_else(|| Upstream {
                name: format!("{}/{}", list.upstream.remote, list.upstream.branch),
                tip: run.upstream.tip.clone(),
                new_commits: 0,
            }),
            stages: stages.clone(),
            items: begin_items,
            estimate: live_estimate(run, list, steps, history, &planning),
            links: o.links.clone().unwrap_or_default(),
            tones: o.tones.clone().unwrap_or_default(),
            harness,
            harness_median_ms: timings::harness_median(history, command),
            elapsed_ms: run.timing.active_ms,
        },
        stage_event(Stage::Fetch, StageState::Start, None, None),
        stage_event(Stage::Fetch, StageState::Done, None, Some(ms("fetch").unwrap_or(0))),
    ];
    // With rebasing off, a move to origin's copy (spec 008), an older copy that
    // was not moved and a divergence (spec 011) show on the patch's fetch row.
    if run.rebased.is_none() {
        for p in &run.plan {
            if let Some(event) = fetch_row(p) {
                events.push(event);
            }
        }
    }
    let calls = |stage: Stage| -> Vec<RunEvent> {
        let mut out = Vec::new();
        for u in &run.harness.uses {
            let (at, id) = harness_item(u);
            if at != stage {
                continue;
            }
            out.push(RunEvent::Harness {
                state: HarnessState::Start,
                stage: at,
                id: id.clone(),
                attempt: u.attempt,
                limit,
                files: None,
                text: None,
                usage: None,
                ok: None,
                reason: None,
            });
            out.push(RunEvent::Harness {
                state: HarnessState::End,
                stage: at,
                id: id.clone(),
                attempt: u.attempt,
                limit,
                files: None,
                text: None,
                usage: u.usage,
                ok: Some(u.ok),
                reason: u.reason.clone().filter(|r| !r.is_empty()),
            });
            if !u.ok {
                out.push(RunEvent::Retry {
                    stage: at,
                    id: id.clone(),
                    why: RetryWhy::Harness,
                    detail: u.reason.clone().unwrap_or_default(),
                });
            }
        }
        out
    };
    if stages.contains(&Stage::Rebase) {
        events.push(stage_event(Stage::Rebase, StageState::Start, None, None));
        for r in run.rebased.iter().flatten() {
            events.push(rebase_item(r, ms(&format!("rebase:{}", r.branch))));
            for f in r.flaky.iter().flatten() {
                events.push(RunEvent::Retry {
                    stage: Stage::Rebase,
                    id: r.branch.clone(),
                    why: RetryWhy::Flaky,
                    detail: format!("{}: {}", f.step, f.log),
                });
            }
        }
        events.extend(calls(Stage::Rebase));
        let cursor = match &run.phase {
            Phase::Rebase { cursor, .. } => *cursor,
            _ => 0,
        };
        if command == Command::Rebase {
            if let Some(at) = targets.get(cursor) {
                events.push(item_event(Stage::Rebase, &at.branch, ItemState::Start, None, None));
            }
        } else {
            events.push(stage_event(
                Stage::Rebase,
                StageState::Done,
                Some(rebase_summary(run.rebased.as_deref().unwrap_or(&[]))),
                Some(stage_ms("rebase")),
            ));
        }
    }
    if command == Command::Build {
        let phase = run.phase.name();
        let cursor = run.merge_cursor();
        events.push(stage_event(Stage::Merge, StageState::Start, None, None));
        for p in run.plan.iter().take(cursor) {
            let outcome = run
                .events
                .iter()
                .rev()
                .find(|e| e.patch.as_deref() == Some(p.display.as_str()) && MERGE_OUTCOMES.contains(&e.kind.as_str()))
                .map_or("merged", |e| e.kind.as_str());
            let state = if skipped(outcome) {
                ItemState::Skipped
            } else {
                ItemState::Done
            };
            events.push(item_event(
                Stage::Merge,
                &p.display,
                state,
                Some(outcome.to_string()),
                ms(&format!("merge:{}", p.display)),
            ));
        }
        if phase == "merge"
            && let Some(merging) = run.plan.get(cursor)
        {
            events.push(item_event(Stage::Merge, &merging.display, ItemState::Start, None, None));
        }
        events.extend(calls(Stage::Merge));
        if phase != "merge" {
            events.push(stage_event(
                Stage::Merge,
                StageState::Done,
                None,
                Some(stage_ms("merge")),
            ));
            events.push(stage_event(Stage::Verify, StageState::Start, None, None));
            for step in steps {
                let has = |kind: &str| {
                    run.events
                        .iter()
                        .any(|e| e.kind == kind && e.step.as_deref() == Some(step.as_str()))
                };
                let took = ms(&format!("step:{step}"));
                if phase == "verify" && run.step() == Some(step.as_str()) {
                    events.push(item_event(Stage::Verify, step, ItemState::Start, None, None));
                } else if has("passed") {
                    let fixed = run.fixes.iter().any(|f| {
                        f.step == *step && f.by == FixBy::Agent && f.acceptance.as_deref().is_none_or(str::is_empty)
                    });
                    let outcome = if has("flaky") {
                        "flaky"
                    } else if fixed {
                        "fixed"
                    } else {
                        "passed"
                    };
                    events.push(item_event(
                        Stage::Verify,
                        step,
                        ItemState::Done,
                        Some(outcome.into()),
                        took,
                    ));
                }
            }
            for e in &run.events {
                if e.kind == "flaky"
                    && let Some(step) = e.step.as_deref().filter(|s| !s.is_empty())
                {
                    events.push(RunEvent::Retry {
                        stage: Stage::Verify,
                        id: step.to_string(),
                        why: RetryWhy::Flaky,
                        detail: e.detail.clone().unwrap_or_default(),
                    });
                }
            }
            events.extend(calls(Stage::Verify));
            if phase != "verify" {
                events.push(stage_event(
                    Stage::Verify,
                    StageState::Done,
                    None,
                    Some(stage_ms("step")),
                ));
                // The acceptance checks of this pass: a check with a result ended, the others wait.
                events.push(stage_event(Stage::Accept, StageState::Start, None, None));
                for patch in &checked {
                    let Some(result) = run.acceptance.iter().find(|a| a.patch == *patch).map(|a| a.result) else {
                        continue;
                    };
                    let state = match result {
                        AcceptanceOutcome::Fail => ItemState::Failed,
                        AcceptanceOutcome::Skipped => ItemState::Skipped,
                        _ => ItemState::Done,
                    };
                    events.push(item_event(
                        Stage::Accept,
                        patch,
                        state,
                        Some(acceptance_name(result).into()),
                        ms(&format!("accept:{patch}")),
                    ));
                }
                for e in &run.events {
                    if e.kind == "flaky"
                        && let Some(patch) = e
                            .patch
                            .as_deref()
                            .filter(|p| !p.is_empty() && checked.iter().any(|c| c == p))
                    {
                        events.push(RunEvent::Retry {
                            stage: Stage::Accept,
                            id: patch.to_string(),
                            why: RetryWhy::Flaky,
                            detail: "failed once".into(),
                        });
                    }
                }
                events.extend(calls(Stage::Accept));
                if phase != "accept" {
                    events.push(stage_event(
                        Stage::Accept,
                        StageState::Done,
                        None,
                        Some(stage_ms("accept")),
                    ));
                }
            }
        }
    }
    events
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::patchlist::Source;
    use crate::core::runstate::{Event, PlannedPatch, Skip, Start, Stop, UpstreamTip};
    use crate::timings::Timing;

    fn no_estimate() -> Estimate {
        Estimate::default()
    }

    fn upstream() -> Upstream {
        Upstream {
            name: "upstream/main".into(),
            tip: "170454d".into(),
            new_commits: 7,
        }
    }

    fn begin_with(items: &[(Stage, &[&str])], f: impl FnOnce(&mut RunEvent)) -> RunEvent {
        let mut e = RunEvent::Begin {
            command: BeginCommand::Build,
            rebase_run: false,
            branch: "integration".into(),
            upstream: upstream(),
            stages: vec![Stage::Fetch, Stage::Merge, Stage::Verify],
            items: items
                .iter()
                .map(|(s, ids)| (*s, ids.iter().map(|i| i.to_string()).collect()))
                .collect(),
            estimate: no_estimate(),
            links: Links::new(),
            tones: BTreeMap::new(),
            harness: Some(HarnessKind::Claude),
            harness_median_ms: None,
            elapsed_ms: 0,
        };
        f(&mut e);
        e
    }

    fn begin(items: &[(Stage, &[&str])]) -> RunEvent {
        begin_with(items, |_| {})
    }

    fn play(events: Vec<(RunEvent, u64)>) -> LiveState {
        play_from(initial(), events)
    }

    fn play_from(s: LiveState, events: Vec<(RunEvent, u64)>) -> LiveState {
        events.into_iter().fold(s, |state, (e, at)| apply(&state, &e, at))
    }

    fn stage(stage: Stage, state: StageState) -> RunEvent {
        stage_event(stage, state, None, None)
    }

    fn item_ev(stage: Stage, id: &str, state: ItemState, outcome: Option<&str>) -> RunEvent {
        item_event(stage, id, state, outcome.map(String::from), None)
    }

    struct Call {
        stage: Stage,
        attempt: u32,
        files: Option<Vec<String>>,
        usage: Option<Usage>,
        ok: Option<bool>,
        reason: Option<String>,
    }

    impl Default for Call {
        fn default() -> Call {
            Call {
                stage: Stage::Merge,
                attempt: 1,
                files: None,
                usage: None,
                ok: None,
                reason: None,
            }
        }
    }

    fn harness(state: HarnessState, id: &str, c: Call) -> RunEvent {
        RunEvent::Harness {
            state,
            stage: c.stage,
            id: id.into(),
            attempt: c.attempt,
            limit: 3,
            files: c.files,
            text: None,
            usage: c.usage,
            ok: c.ok,
            reason: c.reason,
        }
    }

    fn usage(input: f64, output: f64) -> Option<Usage> {
        Some(Usage { input, output })
    }

    fn stage_view(s: &LiveState, name: Stage) -> &StageView {
        s.stages.iter().find(|st| st.name == name).unwrap()
    }

    #[test]
    fn items_move_from_pending_to_running_to_done_with_their_clock() {
        let s = play(vec![
            (begin(&[(Stage::Merge, &["a", "b"])]), 0),
            (stage(Stage::Merge, StageState::Start), 500),
            (item_ev(Stage::Merge, "a", ItemState::Start, None), 1000),
            (item_ev(Stage::Merge, "a", ItemState::Done, Some("merged")), 4000),
        ]);
        let a = item(&s, Stage::Merge, "a").unwrap();
        assert_eq!(
            (a.state, a.outcome.as_deref(), a.ms),
            (ItemStatus::Done, Some("merged"), Some(3000))
        );
        let b = item(&s, Stage::Merge, "b").unwrap();
        assert_eq!((b.state, b.outcome.as_deref(), b.ms), (ItemStatus::Pending, None, None));
        assert_eq!(stage_view(&s, Stage::Merge).state, StageStatus::Running);
        assert_eq!(stage_view(&s, Stage::Verify).state, StageStatus::Pending);
    }

    #[test]
    fn the_reducer_leaves_the_state_it_was_given_alone() {
        let before = play(vec![(begin(&[(Stage::Merge, &["a"])]), 0)]);
        let copy = before.clone();
        apply(&before, &item_ev(Stage::Merge, "a", ItemState::Start, None), 10);
        apply(&before, &RunEvent::Log { text: "x\n".into() }, 10);
        assert_eq!(before, copy);
    }

    #[test]
    fn harness_tokens_add_up_per_item_and_in_total() {
        let s = play(vec![
            (begin(&[(Stage::Merge, &["a", "b"])]), 0),
            (harness(HarnessState::Start, "b", Call::default()), 10),
            (
                harness(
                    HarnessState::End,
                    "b",
                    Call {
                        ok: Some(false),
                        reason: Some("markers".into()),
                        usage: usage(100.0, 10.0),
                        ..Call::default()
                    },
                ),
                20,
            ),
            (
                harness(
                    HarnessState::Start,
                    "b",
                    Call {
                        attempt: 2,
                        ..Call::default()
                    },
                ),
                30,
            ),
            (
                harness(
                    HarnessState::End,
                    "b",
                    Call {
                        attempt: 2,
                        ok: Some(true),
                        usage: usage(50.0, 5.0),
                        ..Call::default()
                    },
                ),
                40,
            ),
        ]);
        let b = item(&s, Stage::Merge, "b").unwrap();
        assert_eq!(b.tokens, usage(150.0, 15.0));
        let tries: Vec<_> = b.tries.iter().map(|t| (t.attempt, t.ok, t.reason.as_deref())).collect();
        assert_eq!(tries, [(1, false, Some("markers")), (2, true, None)]);
        let h = &s.harness;
        assert_eq!(
            (h.calls, h.running, h.input, h.output, h.unknown),
            (2, 0, 150.0, 15.0, 0)
        );
        assert_eq!(s.harness_kind, Some(HarnessKind::Claude));
    }

    #[test]
    fn a_running_harness_call_shows_on_its_item_and_calls_without_usage_count_as_unknown() {
        let mut s = play(vec![
            (begin(&[(Stage::Merge, &["a"])]), 0),
            (
                harness(
                    HarnessState::Start,
                    "a",
                    Call {
                        files: Some(vec!["src/x.ts".into()]),
                        ..Call::default()
                    },
                ),
                100,
            ),
        ]);
        assert_eq!((s.harness.calls, s.harness.running), (1, 1));
        let running = item(&s, Stage::Merge, "a").unwrap().harness.clone().unwrap();
        assert_eq!(
            (running.attempt, running.limit, running.files, running.started_ms),
            (1, 3, vec!["src/x.ts".to_string()], 100)
        );
        s = apply(
            &s,
            &harness(
                HarnessState::End,
                "a",
                Call {
                    ok: Some(true),
                    ..Call::default()
                },
            ),
            900,
        );
        assert_eq!((s.harness.calls, s.harness.running, s.harness.unknown), (1, 0, 1));
        assert_eq!(item(&s, Stage::Merge, "a").unwrap().harness, None);
        assert_eq!(item(&s, Stage::Merge, "a").unwrap().tokens, None);
    }

    #[test]
    fn rejected_tries_count_as_retries() {
        let s = play(vec![
            (begin(&[(Stage::Merge, &["a"]), (Stage::Verify, &["test"])]), 0),
            (
                RunEvent::Retry {
                    stage: Stage::Merge,
                    id: "a".into(),
                    why: RetryWhy::Harness,
                    detail: "conflict markers remain in x".into(),
                },
                10,
            ),
            (
                RunEvent::Retry {
                    stage: Stage::Verify,
                    id: "test".into(),
                    why: RetryWhy::Flaky,
                    detail: "test failed; running it once more".into(),
                },
                20,
            ),
        ]);
        assert_eq!(s.retries, 2);
        assert_eq!(
            s.retries_by,
            RetriesBy {
                flaky: 1,
                harness: 1,
                upstream: 0
            }
        );
        assert_eq!(
            item(&s, Stage::Merge, "a").unwrap().retries,
            [ItemRetry {
                why: RetryWhy::Harness,
                detail: "conflict markers remain in x".into()
            }]
        );
    }

    #[test]
    fn activity_keeps_the_latest_line() {
        let mut activity = harness(HarnessState::Activity, "a", Call::default());
        if let RunEvent::Harness { text, .. } = &mut activity {
            *text = Some("Edit src/x.ts".into());
        }
        let mut s = play(vec![(begin(&[]), 0), (activity, 10)]);
        assert_eq!(s.activity.as_deref(), Some("Edit src/x.ts"));
        for i in 0..600 {
            s = apply(
                &s,
                &RunEvent::Log {
                    text: format!("line {i}\n"),
                },
                20,
            );
        }
        assert_eq!(s.log.len(), 500);
        assert_eq!(s.log[0], "line 100");
        assert_eq!(s.log.last().unwrap(), "line 599");
        assert_eq!(s.activity.as_deref(), Some("line 599"));
    }

    #[test]
    fn log_text_split_across_events_joins_into_lines() {
        let log = |t: &str| RunEvent::Log { text: t.into() };
        let s = play(vec![
            (begin(&[]), 0),
            (log("one\ntw"), 1),
            (log("o\nthree"), 2),
            (log("\n\n"), 3),
        ]);
        assert_eq!(s.log, ["one", "two", "three", ""]);
        assert_eq!(s.activity.as_deref(), Some("three"));
    }

    #[test]
    fn items_and_stages_not_announced_at_the_start_are_added_when_they_appear() {
        let s = play(vec![
            (
                begin_with(&[], |e| {
                    if let RunEvent::Begin { stages, .. } = e {
                        *stages = vec![Stage::Fetch];
                    }
                }),
                0,
            ),
            (stage(Stage::Rebase, StageState::Start), 10),
            (
                RunEvent::Item {
                    stage: Stage::Rebase,
                    id: "mine".into(),
                    state: ItemState::Skipped,
                    outcome: Some("left-alone".into()),
                    detail: Some("checked out".into()),
                    ms: None,
                },
                20,
            ),
        ]);
        let names: Vec<Stage> = s.stages.iter().map(|st| st.name).collect();
        assert_eq!(names, [Stage::Fetch, Stage::Rebase]);
        let mine = item(&s, Stage::Rebase, "mine").unwrap();
        assert_eq!(
            (mine.state, mine.outcome.as_deref(), mine.detail.as_deref()),
            (ItemStatus::Skipped, Some("left-alone"), Some("checked out"))
        );
    }

    /// Parallel fetches (FR-014): fetch items, not announced by the start, are
    /// added as they start (in patch-list order, as the pool starts them);
    /// several run at once, and each keeps its place as they end in another order.
    #[test]
    fn several_fetch_items_run_at_once_and_keep_their_order_as_they_end() {
        let s = play(vec![
            (begin(&[]), 0),
            (stage(Stage::Fetch, StageState::Start), 0),
            (item_ev(Stage::Fetch, "a", ItemState::Start, None), 1000),
            (item_ev(Stage::Fetch, "b", ItemState::Start, None), 1000),
            (item_ev(Stage::Fetch, "c", ItemState::Start, None), 1000),
            (item_ev(Stage::Fetch, "c", ItemState::Done, Some("fetched")), 2000),
            (item_ev(Stage::Fetch, "a", ItemState::Failed, Some("failed")), 3000),
        ]);
        let shown: Vec<(&str, ItemStatus, Option<u64>)> = s.items[&Stage::Fetch]
            .iter()
            .map(|i| (i.id.as_str(), i.state, i.ms))
            .collect();
        assert_eq!(
            shown,
            [
                ("a", ItemStatus::Failed, Some(2000)),
                ("b", ItemStatus::Running, None),
                ("c", ItemStatus::Done, Some(1000)),
            ]
        );
        assert_eq!(stage_view(&s, Stage::Fetch).state, StageStatus::Running);
    }

    #[test]
    fn stages_take_their_running_time_or_the_time_a_replay_gives_them() {
        let s = play(vec![
            (
                begin_with(&[], |e| {
                    if let RunEvent::Begin { elapsed_ms, .. } = e {
                        *elapsed_ms = 5000;
                    }
                }),
                1000,
            ),
            (stage(Stage::Fetch, StageState::Start), 1000),
            (
                stage_event(
                    Stage::Fetch,
                    StageState::Done,
                    Some("7 upstream commits, 2 patches".into()),
                    None,
                ),
                3500,
            ),
            (stage(Stage::Merge, StageState::Start), 3500),
            (stage_event(Stage::Merge, StageState::Done, None, Some(42)), 9000),
        ]);
        let fetch = stage_view(&s, Stage::Fetch);
        assert_eq!(
            (fetch.state, fetch.ms, fetch.summary.as_deref()),
            (StageStatus::Done, 2500, Some("7 upstream commits, 2 patches"))
        );
        let merge = stage_view(&s, Stage::Merge);
        assert_eq!((merge.state, merge.ms), (StageStatus::Done, 42));
        assert_eq!(
            s.clock,
            LiveClock {
                active_ms: 5000,
                since_ms: Some(1000)
            }
        );
    }

    #[test]
    fn the_fetch_can_name_the_upstream_tip_it_fetched() {
        let fetched = Upstream {
            name: "upstream/main".into(),
            tip: "abcdef1".into(),
            new_commits: 3,
        };
        let s = play(vec![
            (begin(&[]), 0),
            (
                RunEvent::Stage {
                    stage: Stage::Fetch,
                    state: StageState::Done,
                    summary: None,
                    upstream: Some(fetched.clone()),
                    ms: None,
                    links: None,
                    tones: None,
                },
                10,
            ),
        ]);
        assert_eq!(s.upstream, fetched);
    }

    #[test]
    fn a_harness_call_grows_the_estimate_by_the_median_call_until_the_next_estimate() {
        let estimate = Estimate {
            total_ms: Some(60_000.0),
            left_ms: Some(50_000.0),
            ahead_ms: Some(0.0),
            last: None,
        };
        let est = estimate.clone();
        let mut s = play(vec![
            (
                begin_with(&[(Stage::Merge, &["a"])], move |e| {
                    if let RunEvent::Begin {
                        estimate,
                        harness_median_ms,
                        ..
                    } = e
                    {
                        *estimate = est;
                        *harness_median_ms = Some(30_000.0);
                    }
                }),
                0,
            ),
            (harness(HarnessState::Start, "a", Call::default()), 10),
        ]);
        assert_eq!(
            (s.estimate.total_ms, s.estimate.left_ms),
            (Some(90_000.0), Some(80_000.0))
        );
        // A new estimate from the run still counts the call that is running.
        let newer = Estimate {
            total_ms: Some(70_000.0),
            left_ms: Some(40_000.0),
            ..estimate
        };
        s = apply(&s, &RunEvent::Estimate { estimate: newer }, 20);
        assert_eq!(
            (s.estimate.total_ms, s.estimate.left_ms),
            (Some(100_000.0), Some(70_000.0))
        );
        s = apply(
            &s,
            &harness(
                HarnessState::End,
                "a",
                Call {
                    ok: Some(true),
                    ..Call::default()
                },
            ),
            30,
        );
        assert_eq!(
            (s.estimate.total_ms, s.estimate.left_ms),
            (Some(70_000.0), Some(40_000.0))
        );
        // Rebase items are timed with their harness calls in them: no extra.
        s = apply(
            &s,
            &harness(
                HarnessState::Start,
                "mine",
                Call {
                    stage: Stage::Rebase,
                    ..Call::default()
                },
            ),
            40,
        );
        assert_eq!(
            (s.estimate.total_ms, s.estimate.left_ms),
            (Some(70_000.0), Some(40_000.0))
        );
    }

    #[test]
    fn without_history_a_harness_call_adds_nothing_to_the_estimate() {
        let s = play(vec![
            (
                begin_with(&[(Stage::Merge, &["a"])], |e| {
                    if let RunEvent::Begin { harness_median_ms, .. } = e {
                        *harness_median_ms = Some(30_000.0);
                    }
                }),
                0,
            ),
            (harness(HarnessState::Start, "a", Call::default()), 10),
        ]);
        assert_eq!(s.estimate, no_estimate());
    }

    fn end(
        ok: bool,
        code: i32,
        headline: &str,
        lines: &[&str],
        report: Option<&str>,
        active_ms: Option<u64>,
    ) -> RunEvent {
        RunEvent::End {
            ok,
            code,
            headline: headline.into(),
            lines: lines.iter().map(|l| l.to_string()).collect(),
            report: report.map(String::from),
            active_ms,
            ending: None,
            handoffs: None,
            artifact: None,
            stop: None,
        }
    }

    #[test]
    fn the_end_keeps_the_outcome() {
        let s = play(vec![
            (begin(&[]), 0),
            (
                end(false, 2, "stopped: merge conflict in b", &["  x"], Some("/r.md"), None),
                10,
            ),
        ]);
        assert_eq!(
            s.ended,
            Some(Ended {
                ok: false,
                code: 2,
                headline: "stopped: merge conflict in b".into(),
                lines: vec!["  x".into()],
                report: Some("/r.md".into()),
                active_ms: None,
                ending: None,
                handoffs: None,
                artifact: None,
                stop: None,
            })
        );
    }

    #[test]
    fn a_requested_publish_is_planned_as_the_last_stage_and_timing_key() {
        use crate::core::runstate::PublishRun;
        let mut run = stopped();
        run.push = true;
        let plain = stages_of(&run, true, Some(false));
        assert_eq!(plain.last(), Some(&Stage::Push));
        let keys = planned_keys(&run, &list(), &steps(), &History::default(), &Planning::default());
        assert!(!keys.contains(&"publish".to_string()), "{keys:?}");
        // Only a target set: a terminal may still ask, so nothing is planned.
        run.publish = Some(PublishRun {
            requested: false,
            adopt: false,
            seen: None,
        });
        assert_eq!(stages_of(&run, true, Some(false)), plain);
        run.publish.as_mut().unwrap().requested = true;
        let mut with = plain.clone();
        with.push(Stage::Publish);
        assert_eq!(stages_of(&run, true, Some(false)), with);
        let keys = planned_keys(&run, &list(), &steps(), &History::default(), &Planning::default());
        assert_eq!(&keys[keys.len() - 2..], ["push", "publish"]);
    }

    #[test]
    fn attribute_timing_items_join_estimates_only_after_they_start() {
        let run = stopped();
        let before = planned_keys(&run, &list(), &steps(), &History::default(), &Planning::default());
        assert!(!before.iter().any(|key| key.starts_with("attribute")));

        let mut run = run;
        run.timing.open.insert("attribute".into(), run.timing.active_ms);
        run.timing
            .items
            .insert("attribute-rerun:000000:000001:test:#231".into(), 300);
        let during = planned_keys(&run, &list(), &steps(), &History::default(), &Planning::default());
        assert!(during.contains(&"attribute".to_string()));
        assert!(!during.iter().any(|key| key.starts_with("attribute-rerun:")));
    }

    #[test]
    fn attribute_stage_is_appended_only_when_its_start_event_arrives() {
        let initial = initial();
        assert!(!initial.stages.iter().any(|s| s.name == Stage::Attribute));
        let started = apply(&initial, &stage(Stage::Attribute, StageState::Start), 10);
        assert_eq!(started.stages.last().map(|st| st.name), Some(Stage::Attribute));
        assert_eq!(initial.stages.len() + 1, started.stages.len());
    }

    #[test]
    fn the_attribute_row_names_the_phase_and_what_is_tried() {
        let started = apply(&initial(), &stage(Stage::Attribute, StageState::Start), 10);
        let row = |phase, patch: Option<&str>, other: Option<&str>, place: Option<(usize, usize)>| {
            let progress = RunEvent::AttributeProgress {
                step: "test".into(),
                phase,
                patch: patch.map(String::from),
                other: other.map(String::from),
                index: place.map(|(index, _)| index),
                total: place.map(|(_, total)| total),
            };
            let s = apply(&started, &progress, 20);
            stage_view(&s, Stage::Attribute).summary.clone().unwrap()
        };
        assert_eq!(
            row(None, None, None, None),
            "working out which patches the test fix answered"
        );
        assert_eq!(
            row(Some(AttributePhase::Reproduce), None, None, None),
            "test: reproducing"
        );
        assert_eq!(
            row(Some(AttributePhase::Search), Some("#93"), None, Some((2, 11))),
            "test: merge 2 of 11 · #93"
        );
        assert_eq!(
            row(Some(AttributePhase::Alone), Some("#170"), None, None),
            "test: #170 alone"
        );
        assert_eq!(
            row(Some(AttributePhase::Pair), Some("#170"), Some("#93"), Some((1, 3))),
            "test: pair 1 of 3 · #170 + #93"
        );
    }

    fn list() -> PatchList {
        serde_json::from_value(serde_json::json!({
            "version": 2,
            "upstream": {"repo": "acme/gizmo", "remote": "upstream", "branch": "main"},
            "branch": "integration",
            "patches": [],
            "retired": [],
            "harness": {"command": ["h"], "attempts": 2, "kind": "codex"},
        }))
        .unwrap()
    }

    /// The effective recipe's step names.
    fn steps() -> Vec<String> {
        ["install", "typecheck", "test", "build"].map(String::from).to_vec()
    }

    fn ev(kind: &str, patch: Option<&str>, step: Option<&str>, detail: Option<&str>) -> Event {
        Event {
            kind: kind.into(),
            patch: patch.map(String::from),
            step: step.map(String::from),
            detail: detail.map(String::from),
        }
    }

    fn conflict_use(call: u32, attempt: u32, reason: &str, seconds: f64, usage: Option<Usage>) -> HarnessUse {
        HarnessUse {
            call,
            kind: HarnessTask::Conflict,
            patch: Some("c".into()),
            step: None,
            branch: None,
            attempt,
            ok: false,
            reason: Some(reason.into()),
            seconds,
            usage,
        }
    }

    fn rebased(branch: &str, outcome: RebaseOutcome, reason: Option<&str>) -> RebaseResult {
        serde_json::from_value(serde_json::json!({
            "patch": branch, "branch": branch, "from": "f", "to": "t", "lease": "",
            "outcome": outcome, "reason": reason,
        }))
        .unwrap()
    }

    fn stopped() -> RunState {
        let mut run = RunState::new(
            Command::Build,
            "2026-11-11T10:00:00.000Z".into(),
            Start {
                head: "h".into(),
                branch: Some("main".into()),
                ..Start::default()
            },
            UpstreamTip {
                r#ref: "refs/remotes/upstream/main".into(),
                tip: "170454d0000".into(),
                tracked: None,
                pin: None,
            },
            Phase::Merge { cursor: 2 },
        );
        run.report_dir = "/reports/1".into();
        run.plan = ["a", "b", "c", "d"]
            .iter()
            .map(|d| PlannedPatch {
                substitution: None,
                source: Source::Branch { name: d.to_string() },
                display: d.to_string(),
                description: String::new(),
                commit: Some("c".into()),
                r#ref: "r".into(),
                pr_link: None,
                pr_body: None,
                pr_state: None,
                pin: None,
                acceptance: None,
                skip: (*d == "b").then_some(Skip::Merged),
                merge: None,
                older: None,
                replaced: None,
                held: None,
                divergence: None,
            })
            .collect();
        run.events = vec![
            ev("merged", Some("a"), None, None),
            ev("skipped-merged", Some("b"), None, None),
        ];
        run.stop = Some(Stop {
            code: 5,
            snapshot: Default::default(),
        });
        run.harness.calls = 2;
        run.harness.uses = vec![
            conflict_use(1, 1, "markers", 3.0, None),
            conflict_use(2, 2, "timed out", 4.0, usage(10.0, 1.0)),
        ];
        run.timing = Timing {
            active_ms: 9000,
            items: [("fetch", 1000), ("rebase:mine", 2000), ("merge:a", 500)]
                .iter()
                .map(|(k, v)| (k.to_string(), *v))
                .collect(),
            harness_ms: vec![3000, 4000],
            ..Timing::default()
        };
        run.rebased = Some(vec![
            rebased("mine", RebaseOutcome::Rebased, None),
            rebased("x", RebaseOutcome::Skipped, Some("checked out in /w")),
        ]);
        run
    }

    fn replay(run: &RunState, o: &FromRun, at: u64) -> (Vec<RunEvent>, LiveState) {
        let events = from_run(run, &list(), &steps(), o);
        let s = play(events.iter().map(|e| (e.clone(), at)).collect());
        (events, s)
    }

    fn states(s: &LiveState) -> Vec<(Stage, StageStatus)> {
        s.stages.iter().map(|st| (st.name, st.state)).collect()
    }

    #[test]
    fn a_stopped_run_replays_as_the_state_it_stopped_in() {
        let (events, s) = replay(&stopped(), &FromRun::default(), 50_000);
        let RunEvent::Begin {
            command,
            branch,
            elapsed_ms,
            ..
        } = &events[0]
        else {
            panic!("{:?}", events[0]);
        };
        assert_eq!(
            (*command, branch.as_str(), *elapsed_ms),
            (BeginCommand::Continue, "integration", 9000)
        );
        assert_eq!(s.upstream.tip, "170454d0000");
        let stages: Vec<_> = s.stages.iter().map(|st| (st.name, st.state, st.ms)).collect();
        assert_eq!(
            stages,
            [
                (Stage::Fetch, StageStatus::Done, 1000),
                (Stage::Rebase, StageStatus::Done, 2000),
                (Stage::Merge, StageStatus::Running, 0),
                (Stage::Verify, StageStatus::Pending, 0),
                (Stage::Accept, StageStatus::Pending, 0),
            ]
        );
        let mine = item(&s, Stage::Rebase, "mine").unwrap();
        assert_eq!(
            (mine.state, mine.outcome.as_deref(), mine.ms),
            (ItemStatus::Done, Some("rebased"), Some(2000))
        );
        let x = item(&s, Stage::Rebase, "x").unwrap();
        assert_eq!(
            (x.state, x.outcome.as_deref(), x.detail.as_deref()),
            (ItemStatus::Skipped, Some("left-alone"), Some("checked out in /w"))
        );
        let a = item(&s, Stage::Merge, "a").unwrap();
        assert_eq!(
            (a.state, a.outcome.as_deref(), a.ms),
            (ItemStatus::Done, Some("merged"), Some(500))
        );
        let b = item(&s, Stage::Merge, "b").unwrap();
        assert_eq!(
            (b.state, b.outcome.as_deref()),
            (ItemStatus::Skipped, Some("skipped-merged"))
        );
        let c = item(&s, Stage::Merge, "c").unwrap();
        assert_eq!((c.state, c.tokens), (ItemStatus::Running, usage(10.0, 1.0)));
        let reasons: Vec<_> = c.tries.iter().map(|t| t.reason.as_deref()).collect();
        assert_eq!(reasons, [Some("markers"), Some("timed out")]);
        assert_eq!(item(&s, Stage::Merge, "d").unwrap().state, ItemStatus::Pending);
        let h = &s.harness;
        assert_eq!((h.calls, h.running, h.input, h.output, h.unknown), (2, 0, 10.0, 1.0, 1));
        assert_eq!(s.harness_kind, Some(HarnessKind::Codex));
        assert_eq!(s.retries, 2);
        assert_eq!(s.clock.active_ms, 9000);
    }

    #[test]
    fn a_run_stopped_in_verify_shows_merges_and_passed_steps_done() {
        let mut run = stopped();
        run.phase = Phase::Verify {
            step: Some("test".into()),
            attempts: 0,
        };
        run.rebased = None;
        run.harness.uses = vec![];
        run.events = vec![
            ev("merged", Some("a"), None, None),
            ev("skipped-merged", Some("b"), None, None),
            ev("agent-resolved", Some("c"), None, None),
            ev("skipped-contained", Some("d"), None, None),
            ev("flaky", None, Some("typecheck"), Some("/k.log")),
            ev("passed", None, Some("typecheck"), None),
        ];
        let (_, s) = replay(&run, &FromRun::default(), 0);
        assert_eq!(
            states(&s),
            [
                (Stage::Fetch, StageStatus::Done),
                (Stage::Merge, StageStatus::Done),
                (Stage::Verify, StageStatus::Running),
                (Stage::Accept, StageStatus::Pending),
            ]
        );
        assert_eq!(
            item(&s, Stage::Merge, "c").unwrap().outcome.as_deref(),
            Some("agent-resolved")
        );
        let d = item(&s, Stage::Merge, "d").unwrap();
        assert_eq!(
            (d.state, d.outcome.as_deref()),
            (ItemStatus::Skipped, Some("skipped-contained"))
        );
        let typecheck = item(&s, Stage::Verify, "typecheck").unwrap();
        assert_eq!(
            (typecheck.state, typecheck.outcome.as_deref()),
            (ItemStatus::Done, Some("flaky"))
        );
        assert_eq!(item(&s, Stage::Verify, "test").unwrap().state, ItemStatus::Running);
        assert_eq!(s.retries_by.flaky, 1);
    }

    #[test]
    fn a_run_stopped_in_accept_shows_the_checks_of_its_pass_with_their_results() {
        let mut run = stopped();
        run.phase = Phase::Accept { cursor: 0 };
        run.rebased = None;
        let mut events = vec![
            ev("merged", Some("a"), None, None),
            ev("skipped-merged", Some("b"), None, None),
            ev("merged", Some("c"), None, None),
            ev("merged", Some("d"), None, None),
        ];
        events.extend(steps().iter().map(|s| ev("passed", None, Some(s), None)));
        events.push(ev("flaky", Some("c"), None, Some("/c-flaky.log")));
        run.events = events;
        run.harness.uses = vec![HarnessUse {
            call: 3,
            kind: HarnessTask::Acceptance,
            patch: Some("d".into()),
            step: None,
            branch: None,
            attempt: 1,
            ok: false,
            reason: Some("still failing".into()),
            seconds: 2.0,
            usage: None,
        }];
        run.acceptance = [
            ("a", AcceptanceOutcome::Pass),
            ("c", AcceptanceOutcome::Flaky),
            ("d", AcceptanceOutcome::Fail),
        ]
        .iter()
        .map(|(p, r)| crate::core::runstate::AcceptanceResult {
            patch: p.to_string(),
            result: *r,
            log: None,
            exit: None,
        })
        .collect();
        run.timing = Timing {
            active_ms: 9000,
            items: [("fetch", 1000), ("step:test", 3000), ("accept:a", 700)]
                .iter()
                .map(|(k, v)| (k.to_string(), *v))
                .collect(),
            ..Timing::default()
        };
        // Patches with an acceptance check are its items: `b` was skipped, `e` has none.
        let mut e = run.plan[0].clone();
        e.display = "e".into();
        for p in &mut run.plan {
            p.acceptance = Some(serde_json::from_value(serde_json::json!({"run": ["check", p.display]})).unwrap());
        }
        run.plan.push(e);
        let o = FromRun {
            after_build: true,
            ..FromRun::default()
        };
        let (events, s) = replay(&run, &o, 0);
        let RunEvent::Begin { items, .. } = &events[0] else {
            panic!("{:?}", events[0]);
        };
        assert_eq!(items[&Stage::Accept], ["a", "c", "d"]);
        assert_eq!(
            states(&s),
            [
                (Stage::Fetch, StageStatus::Done),
                (Stage::Merge, StageStatus::Done),
                (Stage::Verify, StageStatus::Done),
                (Stage::Accept, StageStatus::Running),
                (Stage::AfterBuild, StageStatus::Pending),
            ]
        );
        let a = item(&s, Stage::Accept, "a").unwrap();
        assert_eq!(
            (a.state, a.outcome.as_deref(), a.ms),
            (ItemStatus::Done, Some("pass"), Some(700))
        );
        let c = item(&s, Stage::Accept, "c").unwrap();
        assert_eq!((c.state, c.outcome.as_deref()), (ItemStatus::Done, Some("flaky")));
        let d = item(&s, Stage::Accept, "d").unwrap();
        assert_eq!((d.state, d.outcome.as_deref()), (ItemStatus::Failed, Some("fail")));
        let reasons: Vec<_> = d.tries.iter().map(|t| t.reason.as_deref()).collect();
        assert_eq!(reasons, [Some("still failing")]);
        assert!(item(&s, Stage::Accept, "e").is_none());
        assert_eq!((s.retries_by.flaky, s.retries_by.harness), (1, 1));
    }

    #[test]
    fn a_run_past_its_checks_has_the_accept_stage_done() {
        let mut run = stopped();
        run.phase = Phase::Report;
        run.rebased = None;
        run.harness.uses = vec![];
        run.acceptance = vec![];
        let (_, s) = replay(&run, &FromRun::default(), 0);
        assert_eq!(
            states(&s),
            [
                (Stage::Fetch, StageStatus::Done),
                (Stage::Merge, StageStatus::Done),
                (Stage::Verify, StageStatus::Done),
                (Stage::Accept, StageStatus::Done),
            ]
        );
    }

    #[test]
    fn the_end_keeps_the_runs_active_time() {
        let s = play(vec![
            (begin(&[]), 0),
            (end(true, 0, "built", &[], None, Some(548_000)), 10),
        ]);
        assert_eq!(s.ended.unwrap().active_ms, Some(548_000));
    }

    #[test]
    fn an_item_keeps_the_files_its_harness_calls_named_after_they_end() {
        let files = |f: &[&str]| Some(f.iter().map(|s| s.to_string()).collect());
        let s = play(vec![
            (begin(&[(Stage::Merge, &["a"])]), 0),
            (
                harness(
                    HarnessState::Start,
                    "a",
                    Call {
                        files: files(&["src/x.ts", "src/y.ts"]),
                        ..Call::default()
                    },
                ),
                10,
            ),
            (
                harness(
                    HarnessState::End,
                    "a",
                    Call {
                        ok: Some(false),
                        reason: Some("markers".into()),
                        ..Call::default()
                    },
                ),
                20,
            ),
            (
                harness(
                    HarnessState::Start,
                    "a",
                    Call {
                        attempt: 2,
                        files: files(&["src/y.ts", "src/z.ts"]),
                        ..Call::default()
                    },
                ),
                30,
            ),
            (
                harness(
                    HarnessState::End,
                    "a",
                    Call {
                        attempt: 2,
                        ok: Some(true),
                        ..Call::default()
                    },
                ),
                40,
            ),
        ]);
        let a = item(&s, Stage::Merge, "a").unwrap();
        assert_eq!(a.harness, None);
        assert_eq!(a.files, ["src/x.ts", "src/y.ts", "src/z.ts"]);
        let fresh = play(vec![(begin(&[(Stage::Merge, &["b"])]), 0)]);
        assert!(item(&fresh, Stage::Merge, "b").unwrap().files.is_empty());
    }

    #[test]
    fn a_stages_links_join_the_ones_its_begin_named() {
        let s = play(vec![
            (
                begin_with(&[(Stage::Merge, &["a"])], |e| {
                    if let RunEvent::Begin { links, .. } = e {
                        links.insert("a".into(), "https://example.com/a".into());
                    }
                }),
                0,
            ),
            (
                RunEvent::Stage {
                    stage: Stage::Verify,
                    state: StageState::Start,
                    summary: None,
                    upstream: None,
                    ms: None,
                    links: Some([("test".to_string(), "file:///r/steps/test.log".to_string())].into()),
                    tones: None,
                },
                1,
            ),
        ]);
        let expected: Links = [
            ("a".to_string(), "https://example.com/a".to_string()),
            ("test".to_string(), "file:///r/steps/test.log".to_string()),
        ]
        .into();
        assert_eq!(s.links, expected);
    }

    #[test]
    fn the_rebase_summary_names_each_outcome_and_the_items_keep_their_reasons() {
        let all = [
            rebased("a", RebaseOutcome::Rebased, None),
            rebased("b", RebaseOutcome::Rebased, None),
            rebased("c", RebaseOutcome::Skipped, Some("checked out")),
            rebased("d", RebaseOutcome::Failed, Some("conflict")),
            rebased("e", RebaseOutcome::Failed, Some("")),
        ];
        assert_eq!(rebase_summary(&[]), "nothing to rebase");
        assert_eq!(rebase_summary(&all), "2 rebased · 1 left alone · 2 kept as they were");
        assert_eq!(rebase_summary(&all[3..4]), "1 kept as it was");
        assert_eq!(
            rebase_item(&all[4], Some(7)),
            item_event(
                Stage::Rebase,
                "e",
                ItemState::Skipped,
                Some("not-rebased".into()),
                Some(7)
            )
        );
        let RunEvent::Item { detail, .. } = rebase_item(&all[2], None) else {
            unreachable!()
        };
        assert_eq!(detail.as_deref(), Some("checked out"));
    }

    // --- spec 008: a move's detail on its row ---------------------------------

    fn moved(local: &str, origin: &str) -> crate::core::runstate::Replaced {
        crate::core::runstate::Replaced {
            local: local.repeat(40),
            origin: origin.repeat(40),
            worktree: None,
        }
    }

    #[test]
    fn a_moved_branchs_row_says_it_took_origins_copy_before_its_reason() {
        let detail = |r: &RebaseResult| match rebase_item(r, None) {
            RunEvent::Item { outcome, detail, .. } => (outcome, detail),
            e => panic!("{e:?}"),
        };
        let mut current = rebased("one", RebaseOutcome::Current, None);
        current.replaced = Some(moved("1", "2"));
        assert_eq!(
            detail(&current),
            (
                Some("current".into()),
                Some("took origin's copy (1111111 to 2222222)".into())
            )
        );
        let mut done = rebased("two", RebaseOutcome::Rebased, None);
        done.replaced = Some(moved("3", "4"));
        assert_eq!(
            detail(&done),
            (
                Some("rebased".into()),
                Some("took origin's copy (3333333 to 4444444)".into())
            )
        );
        let mut busy = rebased("three", RebaseOutcome::Skipped, Some("checked out in /w"));
        busy.replaced = Some(moved("5", "6"));
        assert_eq!(
            detail(&busy).1.as_deref(),
            Some("took origin's copy (5555555 to 6666666); checked out in /w")
        );
        // Without a move, as before.
        assert_eq!(detail(&rebased("four", RebaseOutcome::Rebased, None)).1, None);
    }

    // --- spec 011: held older copies and divergences on their rows -----------

    fn held(why: crate::core::runstate::HeldWhy) -> crate::core::runstate::Held {
        crate::core::runstate::Held {
            worktree: "/w".into(),
            origin: "2".repeat(40),
            why,
        }
    }

    fn divergence(n: usize, more: usize, error: bool) -> crate::core::runstate::Divergence {
        crate::core::runstate::Divergence {
            local_only: (0..n).map(|i| format!("123456{i} local")).collect(),
            more,
            error: error.then(|| "fatal: x".to_string()),
            worktree: None,
            origin: "2".repeat(40),
        }
    }

    #[test]
    fn a_held_older_copy_and_a_divergence_get_outcomes_of_their_own_and_their_own_counts() {
        use crate::core::runstate::HeldWhy;
        let ends = |r: &RebaseResult| match rebase_item(r, None) {
            RunEvent::Item {
                state, outcome, detail, ..
            } => (state, outcome, detail),
            e => panic!("{e:?}"),
        };
        let with_held = |b: &str, why: HeldWhy| {
            let mut r = rebased(
                b,
                RebaseOutcome::Skipped,
                Some("the local branch is an older copy of ..."),
            );
            r.stale = Some(true);
            r.held = Some(held(why));
            r
        };
        let with_divergence = |b: &str, d| {
            let mut r = rebased(
                b,
                RebaseOutcome::Skipped,
                Some("the local branch and origin/d have diverged"),
            );
            r.diverged = Some(true);
            r.divergence = Some(d);
            r
        };
        let older = |detail: Option<&str>| {
            (
                ItemState::Skipped,
                Some("older-copy".to_string()),
                detail.map(String::from),
            )
        };
        assert_eq!(ends(&with_held("h", HeldWhy::CheckedOut)), older(None));
        assert_eq!(
            ends(&with_held("h", HeldWhy::Dirty)),
            older(Some("uncommitted changes"))
        );
        assert_eq!(
            ends(&with_held("h", HeldWhy::Rebasing)),
            older(Some("worktree is rebasing it"))
        );
        assert_eq!(
            ends(&with_held("h", HeldWhy::Bisecting)),
            older(Some("worktree is bisecting it"))
        );
        assert_eq!(
            ends(&with_held("h", HeldWhy::MoveFailed("fatal: x".into()))),
            older(Some("taking origin's copy failed"))
        );
        let diverged = |detail: Option<&str>| {
            (
                ItemState::Skipped,
                Some("diverged".to_string()),
                detail.map(String::from),
            )
        };
        assert_eq!(
            ends(&with_divergence("d", divergence(2, 1, false))),
            diverged(Some("3"))
        );
        assert_eq!(ends(&with_divergence("d", divergence(0, 0, true))), diverged(None));
        let all = [
            rebased("a", RebaseOutcome::Rebased, None),
            with_held("h", HeldWhy::CheckedOut),
            with_held("i", HeldWhy::Dirty),
            with_divergence("d", divergence(1, 0, false)),
            rebased("c", RebaseOutcome::Skipped, Some("checked out in /w")),
            rebased("f", RebaseOutcome::Failed, Some("conflict")),
        ];
        assert_eq!(
            rebase_summary(&all),
            "1 rebased · 2 older copies · 1 diverged · 1 left alone · 1 kept as it was"
        );
        assert_eq!(rebase_summary(&all[1..2]), "1 older copy");
    }

    #[test]
    fn continue_replays_the_fetch_rows_of_held_and_diverged_branches_with_rebasing_off() {
        use crate::core::runstate::HeldWhy;
        let mut run = stopped();
        run.rebased = None;
        run.plan[0].held = Some(held(HeldWhy::Dirty));
        run.plan[2].divergence = Some(divergence(2, 0, false));
        let (_, s) = replay(&run, &FromRun::default(), 0);
        let row = |id: &str| {
            let it = item(&s, Stage::Fetch, id).unwrap();
            (it.outcome.clone(), it.detail.clone())
        };
        assert_eq!(
            row("a"),
            (Some("older-copy".into()), Some("uncommitted changes".into()))
        );
        assert_eq!(row("c"), (Some("diverged".into()), Some("2".into())));
        // With rebasing on, the rebase rows say it; the fetch rows stay as they were.
        let mut run = stopped();
        run.plan[0].held = Some(held(HeldWhy::Dirty));
        let (_, s) = replay(&run, &FromRun::default(), 0);
        assert!(item(&s, Stage::Fetch, "a").is_none());
    }

    #[test]
    fn continue_replays_the_fetch_rows_of_branches_moved_with_rebasing_off() {
        let mut run = stopped();
        run.rebased = None;
        run.plan[0].replaced = Some(moved("1", "2"));
        let (_, s) = replay(&run, &FromRun::default(), 0);
        let a = item(&s, Stage::Fetch, "a").unwrap();
        assert_eq!(
            (a.state, a.outcome.as_deref(), a.detail.as_deref()),
            (
                ItemStatus::Done,
                Some("fetched"),
                Some("took origin's copy (1111111 to 2222222)")
            )
        );
        assert!(item(&s, Stage::Fetch, "c").is_none());
        // With rebasing on, the move shows on the rebase row; the fetch row stays as it was.
        let mut run = stopped();
        run.plan[0].replaced = Some(moved("1", "2"));
        let (_, s) = replay(&run, &FromRun::default(), 0);
        assert!(item(&s, Stage::Fetch, "a").is_none());
    }
}
