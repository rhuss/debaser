//! A run's timings and the history of finished runs that estimates come from
//! (port of `src/timings/timings.ts`).
//!
//! The history lives in `timings.json` as `{"version": 2, "runs": [...]}`, each
//! run `{command, finished_at, partial, active_ms, items, harness_ms}`, the last
//! 20 kept. Durations are whole milliseconds. Estimates are `f64`, because a
//! median of an even count can end in `.5`; consumers round with
//! `core::text::js_round`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize, Serializer};
use serde_json::Value;

use crate::core::errors::Result;
use crate::core::json::write_json_atomic;
use crate::core::paths::Paths;

/// Durations in milliseconds by item key. Sorted by key: every reader sums
/// them or takes medians, so 0.1.2's insertion order never shows.
pub type Items = BTreeMap<String, u64>;

/// Where the per-process clock of a [`Timing`] stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Tick {
    /// Not ticked in this process yet: a run loaded by `continue` starts
    /// counting at its first tick.
    #[default]
    Unset,
    /// Waiting on the user, until `resume`.
    Paused,
    /// The clock reading the active time was last brought up to.
    At(u64),
}

/// A run's timings so far, kept in its run state so a `continue` goes on counting.
/// `active_ms` counts only the time debaser was running: not the time the run sat
/// stopped, nor the time a question waited for its answer.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Timing {
    pub active_ms: u64,
    /// Finished items: `fetch`, `rebase:<branch>`, `merge:<patch>` (without its harness
    /// calls), `step:<name>` and its upstream reruns, `attribute` for stage time,
    /// `attribute-rerun:<sequence>:<fix>:<step>:<candidate>` for per-patch estimates, `after-build`,
    /// `push`. An item run again adds to its time.
    pub items: Items,
    /// Each harness call's duration, in order.
    pub harness_ms: Vec<u64>,
    /// Items started and not ended yet: `active_ms` at their start, so an item a stop
    /// interrupted takes the active time on both sides of it. Left out of the file
    /// when empty.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub open: Items,
    /// Per process, never saved: a deserialized timing starts [`Tick::Unset`].
    #[serde(skip)]
    pub tick: Tick,
}

/// Two timings are equal when their saved fields are: the per-process tick is
/// no part of the value (0.1.2 kept it outside the run state).
impl PartialEq for Timing {
    fn eq(&self, other: &Timing) -> bool {
        self.active_ms == other.active_ms
            && self.items == other.items
            && self.harness_ms == other.harness_ms
            && self.open == other.open
    }
}

impl Eq for Timing {}

/// The commands whose runs are timed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Command {
    Build,
    Rebase,
}

impl Command {
    /// The command's name: `build` or `rebase`.
    pub fn as_str(self) -> &'static str {
        match self {
            Command::Build => "build",
            Command::Rebase => "rebase",
        }
    }
}

/// One finished run in the history.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryRun {
    pub command: Command,
    pub finished_at: String,
    /// A rolled-back run, which older tools recorded with the items it finished;
    /// estimates leave it out.
    pub partial: bool,
    pub active_ms: u64,
    pub items: Items,
    pub harness_ms: Vec<u64>,
}

/// The recorded runs, oldest first. Serializes as the file: `{"version": 2, "runs": [...]}`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct History {
    pub runs: Vec<HistoryRun>,
}

/// The history file's format version.
const VERSION: u32 = 2;

#[derive(Serialize)]
struct HistoryFile<'a> {
    version: u32,
    runs: &'a [HistoryRun],
}

impl Serialize for History {
    fn serialize<S: Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        HistoryFile {
            version: VERSION,
            runs: &self.runs,
        }
        .serialize(s)
    }
}

/// How long a run takes, from the history.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Estimate {
    /// Done durations plus the estimates of what is left; `None` without history.
    pub total_ms: Option<f64>,
    pub left_ms: Option<f64>,
    /// How much faster than the last finished run at the same point; negative is behind.
    pub ahead_ms: Option<f64>,
    pub last: Option<HistoryRun>,
}

/// The history file in debaser's directory `dir`.
pub fn history_path(dir: &Path) -> PathBuf {
    Paths::new(dir).timings()
}

/// How many runs the history keeps.
const KEEP: usize = 20;
/// How many recorded durations an estimate takes the median of.
const WINDOW: usize = 5;
/// A duration this many times the median of its peers, and at least `OUTLIER_GAP_MS`
/// above it, is left out: a laptop that slept through a step counts the sleep.
const OUTLIER_FACTOR: f64 = 3.0;
const OUTLIER_GAP_MS: f64 = 5.0 * 60_000.0;

/// Adds the time since the last tick to the run's active time.
pub fn tick(t: &mut Timing, now_ms: u64) {
    match t.tick {
        Tick::Paused => return,
        Tick::Unset => {}
        Tick::At(last) => t.active_ms += now_ms.saturating_sub(last),
    }
    t.tick = Tick::At(now_ms);
}

/// Stops counting, for a wait on the user, until `resume`.
pub fn pause(t: &mut Timing, now_ms: u64) {
    tick(t, now_ms);
    t.tick = Tick::Paused;
}

/// Counts again from `now_ms`, after a pause or in a new process.
pub fn resume(t: &mut Timing, now_ms: u64) {
    t.tick = Tick::At(now_ms);
}

/// Starts an item: notes the active time it starts at.
pub fn start_item(t: &mut Timing, key: &str, now_ms: u64) {
    tick(t, now_ms);
    t.open.insert(key.to_string(), t.active_ms);
}

/// Ends an item and adds its active time, less `except_ms` (harness calls inside it),
/// to it; returns that time (0 for an item never started).
pub fn end_item(t: &mut Timing, key: &str, now_ms: u64, except_ms: u64) -> u64 {
    tick(t, now_ms);
    let Some(start) = t.open.remove(key) else {
        return 0;
    };
    let ms = t.active_ms.saturating_sub(start).saturating_sub(except_ms);
    *t.items.entry(key.to_string()).or_insert(0) += ms;
    ms
}

/// Keeps a finished harness call's duration; only accepted calls are recorded.
pub fn harness_call(t: &mut Timing, ms: u64) {
    t.harness_ms.push(ms);
}

/// A recorded run with the fields an estimate reads, else `None` (port of
/// `wellFormed`): a known command, a string `finished_at`, a boolean `partial`,
/// an `active_ms`, an `items` object and a `harness_ms` array, every duration a
/// whole number of milliseconds.
fn well_formed(r: &Value) -> Option<HistoryRun> {
    HistoryRun::deserialize(r).ok()
}

/// The recorded runs, oldest first; a missing or unreadable file, or one of
/// another version, is no history, and a run entry an estimate can't read is left out.
pub fn load_history(dir: &Path) -> History {
    let Ok(bytes) = std::fs::read(history_path(dir)) else {
        return History::default();
    };
    let Ok(h) = serde_json::from_str::<Value>(&String::from_utf8_lossy(&bytes)) else {
        return History::default();
    };
    match (
        h.get("version").and_then(Value::as_f64),
        h.get("runs").and_then(Value::as_array),
    ) {
        (Some(v), Some(runs)) if v == f64::from(VERSION) => History {
            runs: runs.iter().filter_map(well_formed).collect(),
        },
        _ => History::default(),
    }
}

/// Appends a run, keeping the last 20.
pub fn record(dir: &Path, run: HistoryRun) -> Result<()> {
    let mut h = load_history(dir);
    h.runs.push(run);
    let excess = h.runs.len().saturating_sub(KEEP);
    h.runs.drain(..excess);
    std::fs::create_dir_all(dir)?;
    write_json_atomic(&history_path(dir), &h)
}

/// The history entry for a run as it is now.
pub fn history_run(t: &Timing, command: Command, partial: bool, finished_at_iso: String) -> HistoryRun {
    HistoryRun {
        command,
        finished_at: finished_at_iso,
        partial,
        active_ms: t.active_ms,
        items: t.items.clone(),
        harness_ms: t.harness_ms.clone(),
    }
}

fn median(values: &[f64]) -> Option<f64> {
    if values.is_empty() {
        return None;
    }
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    let mid = sorted.len() >> 1;
    Some(if sorted.len() % 2 == 1 {
        sorted[mid]
    } else {
        (sorted[mid - 1] + sorted[mid]) / 2.0
    })
}

/// Whether each of `values` is typical: not far above the median of the others.
/// A lone value has no peers and is typical.
pub fn typical(values: &[f64]) -> Vec<bool> {
    values
        .iter()
        .enumerate()
        .map(|(i, &v)| {
            let others: Vec<f64> = values
                .iter()
                .enumerate()
                .filter(|&(j, _)| j != i)
                .map(|(_, &x)| x)
                .collect();
            match median(&others) {
                None => true,
                Some(m) => v <= m * OUTLIER_FACTOR || v - m < OUTLIER_GAP_MS,
            }
        })
        .collect()
}

fn without_outliers(values: &[f64]) -> Vec<f64> {
    values
        .iter()
        .zip(typical(values))
        .filter(|&(_, keep)| keep)
        .map(|(&v, _)| v)
        .collect()
}

/// JavaScript's `slice(-n)`: the last `n` values, or all of them when fewer.
fn tail<T>(values: &[T], n: usize) -> &[T] {
    &values[values.len().saturating_sub(n)..]
}

/// `merge:a` belongs to `merge`; an item without a colon is its own stage.
fn stage(key: &str) -> &str {
    key.split(':').next().unwrap_or(key)
}

/// How long a run of `command` takes, from earlier finished runs of it: each
/// planned item not done yet is the median of its last 5 recorded durations, an
/// item never seen the median of its stage's items in the last 5 runs, a stage
/// never seen nothing. Outliers are left out first, and the last run compared
/// against is the latest whose active time isn't one.
pub fn estimate(h: &History, command: Command, planned: &[String], done: &Items, active_ms: u64) -> Estimate {
    let runs: Vec<&HistoryRun> = h.runs.iter().filter(|r| r.command == command && !r.partial).collect();
    if runs.is_empty() {
        return Estimate::default();
    }
    let recent = tail(&runs, WINDOW);
    let left: Vec<f64> = planned
        .iter()
        .filter(|key| !done.contains_key(key.as_str()))
        .map(|key| {
            let recorded: Vec<f64> = runs
                .iter()
                .filter_map(|r| r.items.get(key))
                .map(|&v| v as f64)
                .collect();
            // `own` is empty exactly when its median is `None`.
            if let Some(m) = median(tail(&without_outliers(&recorded), WINDOW)) {
                return m;
            }
            let s = stage(key);
            let peers: Vec<f64> = recent
                .iter()
                .flat_map(|r| r.items.iter().filter(|(k, _)| stage(k) == s).map(|(_, &v)| v as f64))
                .collect();
            median(&without_outliers(&peers)).unwrap_or(0.0)
        })
        .collect();
    let total_ms = done
        .iter()
        .filter(|(key, _)| !key.starts_with("attribute-rerun:"))
        .map(|(_, &duration)| duration as f64)
        .sum::<f64>()
        + left.iter().sum::<f64>();
    let usual = typical(&runs.iter().map(|r| r.active_ms as f64).collect::<Vec<_>>());
    let last = runs
        .iter()
        .zip(&usual)
        .rev()
        .find(|&(_, &u)| u)
        .map(|(r, _)| (*r).clone());
    let ahead_ms = last.as_ref().map(|last| {
        let shared = done
            .keys()
            .filter(|key| !key.starts_with("attribute-rerun:"))
            .filter_map(|key| last.items.get(key).map(|&v| (v, done[key])));
        let (was, now) = shared.fold((0.0, 0.0), |(was, now), (a, b)| (was + a as f64, now + b as f64));
        was - now
    });
    Estimate {
        total_ms: Some(total_ms),
        left_ms: Some(0f64.max(total_ms - active_ms as f64)),
        ahead_ms,
        last,
    }
}

/// The median of the last 5 harness calls in finished runs of `command`, outliers
/// left out; `None` without any. A call isn't predicted: the live view adds this when one starts.
pub fn harness_median(h: &History, command: Command) -> Option<f64> {
    let calls: Vec<f64> = h
        .runs
        .iter()
        .filter(|r| r.command == command && !r.partial)
        .flat_map(|r| r.harness_ms.iter().map(|&v| v as f64))
        .collect();
    median(tail(&without_outliers(&calls), WINDOW))
}

/// The latest duration for one isolated attribution rerun, if history has a
/// finished run that recorded candidate timings.
pub fn attribute_rerun_latest(h: &History, command: Command) -> Option<f64> {
    let rerun = |key: &str| key.starts_with("attribute-rerun:");
    let run = h
        .runs
        .iter()
        .rev()
        .find(|r| r.command == command && !r.partial && r.items.keys().any(|key| rerun(key)))?;
    run.items
        .iter()
        .filter(|(key, _)| rerun(key))
        .next_back()
        .map(|(_, &duration)| duration as f64)
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU32, Ordering};

    use serde_json::json;

    use super::*;
    use crate::core::json::{to_compact, to_pretty};

    const S: u64 = 1000;
    const MIN: u64 = 60 * S;

    /// A finished build with `items`, its active time their sum, each a minute
    /// after the one before.
    fn past(items: &[(&str, u64)]) -> HistoryRun {
        static AT: AtomicU32 = AtomicU32::new(0);
        let n = AT.fetch_add(1, Ordering::SeqCst) + 1;
        let items: Items = items.iter().map(|&(k, v)| (k.to_string(), v)).collect();
        HistoryRun {
            command: Command::Build,
            finished_at: format!("2026-11-01T{:02}:{:02}:00.000Z", 10 + n / 60, n % 60),
            partial: false,
            active_ms: items.values().sum(),
            items,
            harness_ms: Vec::new(),
        }
    }
    fn history(runs: Vec<HistoryRun>) -> History {
        History { runs }
    }
    fn merges() -> Vec<HistoryRun> {
        [10, 20, 30, 40, 50, 60]
            .iter()
            .map(|n| past(&[("fetch", 5 * S), ("merge:a", n * S)]))
            .collect()
    }
    fn keys(k: &[&str]) -> Vec<String> {
        k.iter().map(|s| s.to_string()).collect()
    }
    fn done(items: &[(&str, u64)]) -> Items {
        items.iter().map(|&(k, v)| (k.to_string(), v)).collect()
    }
    fn none() -> Estimate {
        Estimate {
            total_ms: None,
            left_ms: None,
            ahead_ms: None,
            last: None,
        }
    }

    /// A fresh directory under the system's temporary one, removed on drop.
    struct Scratch(PathBuf);
    impl Scratch {
        fn new(tag: &str) -> Scratch {
            static N: AtomicU32 = AtomicU32::new(0);
            let n = N.fetch_add(1, Ordering::SeqCst);
            let d = std::env::temp_dir().join(format!("debaser-timings-{tag}-{}-{n}", std::process::id()));
            let _ = std::fs::remove_dir_all(&d);
            Scratch(d)
        }
    }
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn estimate_uses_the_median_of_the_last_5_runs_per_item() {
        let e = estimate(
            &history(merges()),
            Command::Build,
            &keys(&["fetch", "merge:a"]),
            &done(&[]),
            0,
        );
        assert_eq!(e.total_ms, Some((5000 + 40000) as f64));
        assert_eq!(e.left_ms, Some(45000.0));
    }

    #[test]
    fn an_unseen_item_takes_its_stages_median() {
        let runs = vec![
            past(&[("merge:a", 10 * S), ("merge:b", 30 * S)]),
            past(&[("merge:a", 20 * S), ("merge:c", 90 * S)]),
        ];
        let e = estimate(
            &history(runs),
            Command::Build,
            &keys(&["merge:a", "merge:new", "step:test"]),
            &done(&[]),
            0,
        );
        // merge:a: median(10, 20) = 15; merge:new: median(10, 30, 20, 90) = 25; step: never seen, nothing.
        assert_eq!(e.total_ms, Some((15 * S + 25 * S) as f64));
    }

    #[test]
    fn done_items_count_as_they_took_and_left_is_what_remains_of_the_total() {
        let e = estimate(
            &history(merges()),
            Command::Build,
            &keys(&["fetch", "merge:a"]),
            &done(&[("fetch", 7 * S)]),
            9 * S,
        );
        assert_eq!(e.total_ms, Some((7 * S + 40 * S) as f64));
        assert_eq!(e.left_ms, Some((38 * S) as f64));
        let e = estimate(
            &history(merges()),
            Command::Build,
            &keys(&["fetch"]),
            &done(&[("fetch", 7 * S)]),
            99 * S,
        );
        assert_eq!(e.left_ms, Some(0.0));
    }

    #[test]
    fn no_history_means_no_estimate() {
        let e = estimate(
            &history(vec![]),
            Command::Build,
            &keys(&["fetch", "merge:a"]),
            &done(&[("fetch", 1000)]),
            1000,
        );
        assert_eq!(e, none());
        // Another command's runs are no history for this one.
        let e = estimate(&history(merges()), Command::Rebase, &keys(&["fetch"]), &done(&[]), 0);
        assert_eq!(e.total_ms, None);
    }

    #[test]
    fn attribute_rerun_estimate_uses_the_latest_candidate_timing() {
        let hist = history(vec![past(&[
            ("attribute", 80_000),
            ("attribute-rerun:000000:000001:test:#231", 1_000),
            ("attribute-rerun:000001:000001:test:#232", 3_000),
        ])]);
        assert_eq!(attribute_rerun_latest(&hist, Command::Build), Some(3_000.0));
        let no_candidates = history(vec![past(&[("attribute", 500)])]);
        assert_eq!(attribute_rerun_latest(&no_candidates, Command::Build), None);
    }

    #[test]
    fn attribute_rerun_details_do_not_double_count_the_attribute_stage_in_ahead_comparisons() {
        let last = past(&[
            ("attribute", 10_000),
            ("attribute-rerun:000000:000001:test:#231", 3_000),
        ]);
        let estimate = estimate(
            &history(vec![last]),
            Command::Build,
            &keys(&["attribute"]),
            &done(&[("attribute", 12_000), ("attribute-rerun:000000:000001:test:#231", 500)]),
            12_000,
        );
        assert_eq!(estimate.ahead_ms, Some(-2_000.0));
        assert_eq!(estimate.total_ms, Some(12_000.0));
    }

    #[test]
    fn ahead_compares_with_the_last_finished_run_of_the_same_command() {
        let last = past(&[("fetch", 6000), ("merge:a", 20000), ("merge:b", 9000)]);
        let runs = vec![
            past(&[("fetch", 1000), ("merge:a", 1000)]),
            last.clone(),
            HistoryRun {
                partial: true,
                ..past(&[("fetch", 1), ("merge:a", 1)])
            },
            HistoryRun {
                command: Command::Rebase,
                ..past(&[("fetch", 2), ("merge:a", 2)])
            },
        ];
        let e = estimate(
            &history(runs.clone()),
            Command::Build,
            &keys(&["fetch", "merge:a", "merge:b"]),
            &done(&[("fetch", 4000), ("merge:a", 18000)]),
            22000,
        );
        assert_eq!(e.last, Some(last));
        assert_eq!(e.ahead_ms, Some(4000.0));
        // A done item the last run lacked doesn't count either way.
        let e = estimate(
            &history(runs),
            Command::Build,
            &[],
            &done(&[("fetch", 4000), ("merge:new", 50000)]),
            0,
        );
        assert_eq!(e.ahead_ms, Some(2000.0));
    }

    #[test]
    fn rolled_back_runs_an_older_tool_recorded_are_no_history() {
        let partial = HistoryRun {
            partial: true,
            ..past(&[("fetch", 3 * S)])
        };
        let e = estimate(
            &history(vec![partial]),
            Command::Build,
            &keys(&["fetch"]),
            &done(&[]),
            0,
        );
        assert_eq!(e, none());
        let partial = HistoryRun {
            partial: true,
            harness_ms: vec![3 * S],
            ..past(&[])
        };
        assert_eq!(harness_median(&history(vec![partial]), Command::Build), None);
    }

    #[test]
    fn a_duration_far_above_its_peers_is_an_outlier_small_or_close_ones_arent() {
        let ms = |v: &[u64]| v.iter().map(|&x| x as f64).collect::<Vec<_>>();
        assert_eq!(typical(&[]), Vec::<bool>::new());
        assert_eq!(typical(&ms(&[90 * MIN])), [true]);
        // A step a laptop slept through.
        assert_eq!(
            typical(&ms(&[2 * MIN, 3 * MIN, 95 * MIN, 2 * MIN])),
            [true, true, false, true]
        );
        // With two, the long one is the odd one out.
        assert_eq!(typical(&ms(&[95 * MIN, 3 * MIN])), [false, true]);
        // Three times as long but only seconds more: noise, not sleep.
        assert_eq!(typical(&ms(&[10 * S, 40 * S, 12 * S])), [true, true, true]);
    }

    #[test]
    fn estimates_leave_out_outliers_and_the_last_run_is_the_latest_without_one() {
        let usual = past(&[("fetch", MIN), ("step:test", 4 * MIN)]);
        let slept = past(&[("fetch", MIN), ("step:test", 120 * MIN)]);
        let e = estimate(
            &history(vec![
                usual.clone(),
                past(&[("fetch", MIN), ("step:test", 5 * MIN)]),
                slept.clone(),
            ]),
            Command::Build,
            &keys(&["step:test"]),
            &done(&[]),
            0,
        );
        assert_eq!(e.total_ms, Some(4.5 * MIN as f64));
        assert_eq!(e.last.map(|r| r.items["step:test"]), Some(5 * MIN));
        // The stage median for an unseen item, and the harness median, likewise.
        let e = estimate(
            &history(vec![usual, slept]),
            Command::Build,
            &keys(&["step:new"]),
            &done(&[]),
            0,
        );
        assert_eq!(e.total_ms, Some((4 * MIN) as f64));
        let calls = HistoryRun {
            harness_ms: vec![2 * MIN, 3 * MIN, 200 * MIN],
            ..past(&[])
        };
        assert_eq!(
            harness_median(&history(vec![calls]), Command::Build),
            Some(2.5 * MIN as f64)
        );
    }

    #[test]
    fn history_keeps_the_last_20_runs_and_survives_a_corrupt_file() {
        let scratch = Scratch::new("keep");
        let dir = scratch.0.as_path();
        assert_eq!(load_history(dir), History::default());
        for i in 0..25 {
            record(dir, past(&[("fetch", i)])).unwrap();
        }
        let kept = load_history(dir).runs;
        assert_eq!(kept.len(), 20);
        assert_eq!(
            kept.iter().map(|r| r.items["fetch"]).collect::<Vec<_>>(),
            (5..25).collect::<Vec<u64>>()
        );
        let text = std::fs::read_to_string(history_path(dir)).unwrap();
        assert!(
            text.starts_with(
                "{\n  \"version\": 2,\n  \"runs\": [\n    {\n      \"command\": \"build\",\n      \"finished_at\": "
            ),
            "{text}"
        );
        assert_eq!(text, to_pretty(&History { runs: kept }));
        std::fs::write(history_path(dir), "{").unwrap();
        assert_eq!(load_history(dir), History::default());
        // A file of another version (0.1.x wrote version 1) is no history either.
        for version in [1, 3] {
            let other = json!({"version": version, "runs": [past(&[("fetch", 1)])]});
            std::fs::write(history_path(dir), other.to_string()).unwrap();
            assert_eq!(load_history(dir), History::default());
        }
    }

    #[test]
    fn malformed_history_entries_are_left_out_the_rest_kept() {
        let scratch = Scratch::new("malformed");
        let dir = scratch.0.as_path();
        std::fs::create_dir_all(dir).unwrap();
        let good = past(&[("fetch", 7)]);
        let g = serde_json::to_value(&good).unwrap();
        let with = |key: &str, v: Value| {
            let mut run = g.clone();
            run[key] = v;
            run
        };
        let file = json!({
            "version": 2,
            "runs": [
                {"command": "build", "finished_at": "x", "partial": false, "active_ms": 1, "harness_ms": []},
                g.clone(),
                with("items", json!({"fetch": "slow"})),
                with("command", json!("deploy")),
                with("harness_ms", Value::Null),
                null,
                // Rust only: durations are whole milliseconds, and a 0.1.x
                // `rebuild` run is not renamed (v2 history is written by Rust only).
                with("items", json!({"fetch": 1.5})),
                with("command", json!("rebuild")),
            ],
        });
        std::fs::write(history_path(dir), file.to_string()).unwrap();
        assert_eq!(load_history(dir).runs, vec![good]);
        let e = estimate(&load_history(dir), Command::Build, &keys(&["fetch"]), &done(&[]), 0);
        assert_eq!(e.total_ms, Some(7.0));
    }

    #[test]
    fn the_median_harness_call_takes_the_last_5_calls_of_the_command() {
        assert_eq!(harness_median(&history(vec![]), Command::Build), None);
        let calls = |command: Command, harness_ms: Vec<u64>| HistoryRun {
            command,
            harness_ms,
            ..past(&[])
        };
        let h = history(vec![
            calls(Command::Build, vec![100 * S, S]),
            calls(Command::Rebase, vec![500 * S]),
            calls(Command::Build, vec![2 * S, 3 * S, 4 * S]),
            calls(Command::Build, vec![5 * S]),
        ]);
        assert_eq!(harness_median(&h, Command::Build), Some((3 * S) as f64));
        assert_eq!(harness_median(&h, Command::Rebase), Some((500 * S) as f64));
    }

    #[test]
    fn pause_excludes_the_waiting_time() {
        let mut t = Timing::default();
        tick(&mut t, 0);
        pause(&mut t, 1000);
        resume(&mut t, 61000);
        tick(&mut t, 62000);
        assert_eq!(t.active_ms, 2000);
        // Ticks while paused add nothing.
        pause(&mut t, 63000);
        tick(&mut t, 90000);
        resume(&mut t, 100000);
        tick(&mut t, 100500);
        assert_eq!(t.active_ms, 3500);
    }

    #[test]
    fn a_run_loaded_in_a_new_process_counts_from_its_first_tick() {
        let mut t: Timing = serde_json::from_str(r#"{"active_ms": 5000, "items": {}, "harness_ms": []}"#).unwrap();
        tick(&mut t, 1_000_000);
        tick(&mut t, 1_002_000);
        assert_eq!(t.active_ms, 7000);
    }

    #[test]
    fn an_item_takes_the_active_time_between_its_start_and_end_across_a_stop() {
        let mut t = Timing::default();
        tick(&mut t, 0);
        start_item(&mut t, "merge:a", 1000);
        pause(&mut t, 3000);
        resume(&mut t, 50000);
        assert_eq!(end_item(&mut t, "merge:a", 52000, 0), 4000);
        assert_eq!(t.items["merge:a"], 4000);
        // The run state is saved and stopped; `continue` loads it in a new process.
        start_item(&mut t, "merge:b", 53000);
        assert_eq!(
            to_compact(&t),
            r#"{"active_ms":6000,"items":{"merge:a":4000},"harness_ms":[],"open":{"merge:b":6000}}"#
        );
        let mut loaded: Timing = serde_json::from_str(&to_pretty(&t)).unwrap();
        assert_eq!(loaded, t);
        assert_eq!(loaded.tick, Tick::Unset);
        tick(&mut loaded, 900000);
        assert_eq!(end_item(&mut loaded, "merge:b", 902000, 0), 2000);
        // An item run again adds to its time.
        start_item(&mut loaded, "merge:b", 903000);
        assert_eq!(end_item(&mut loaded, "merge:b", 904000, 0), 1000);
        assert_eq!(loaded.items["merge:b"], 3000);
        // An item never started takes nothing.
        assert_eq!(end_item(&mut loaded, "push", 905000, 0), 0);
        assert_eq!(loaded.items.get("push"), None);
        // With nothing open, `open` is left out of the run state.
        assert_eq!(
            to_compact(&loaded),
            r#"{"active_ms":11000,"items":{"merge:a":4000,"merge:b":3000},"harness_ms":[]}"#
        );
    }

    #[test]
    fn an_item_leaves_out_the_harness_time_inside_it() {
        let mut t = Timing::default();
        tick(&mut t, 0);
        start_item(&mut t, "merge:a", 0);
        assert_eq!(end_item(&mut t, "merge:a", 50000, 45000), 5000);
        start_item(&mut t, "merge:b", 50000);
        assert_eq!(end_item(&mut t, "merge:b", 51000, 9000), 0);
    }
}
