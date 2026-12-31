//! Test hook `DEBASER_TEST_EVENTS=<file>`: a sink that appends every run event
//! to the file as one JSON object per line. It stands in for the in-process sink
//! 0.1.2's tests passed to `main` (`tests/integration/live.test.ts`), so the
//! integration tests can read a run's events from the binary. Like that sink, it
//! turns the live view off (`start_view` draws nothing when a sink listens) and
//! leaves plain output unchanged.
//!
//! Only the fields the tests read are written: `t` (the event's kind, as 0.1.2
//! named it) and the event's ids, states and texts. Estimates and harness usage
//! are left out.

use std::fs::OpenOptions;
use std::io::Write;
use std::path::PathBuf;
use std::sync::Mutex;

use serde_json::{Map, Value, json};

use super::events::{HarnessState, ItemState, RetryWhy, RunEvent, Sink, StageState, Upstream};

/// The hook's variable.
pub const VAR: &str = "DEBASER_TEST_EVENTS";

/// A sink that appends each event to `path`. A write that fails is ignored, as
/// whatever goes wrong in a sink stays in it.
pub fn file_sink(path: PathBuf) -> Sink {
    let lock = Mutex::new(());
    Box::new(move |event| {
        let _held = lock.lock().unwrap_or_else(|e| e.into_inner());
        if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(&path) {
            let _ = writeln!(file, "{}", to_json(&event));
        }
    })
}

fn upstream(u: &Upstream) -> Value {
    json!({ "name": u.name, "tip": u.tip, "newCommits": u.new_commits })
}

fn stage_state(s: StageState) -> &'static str {
    match s {
        StageState::Start => "start",
        StageState::Done => "done",
    }
}

fn item_state(s: ItemState) -> &'static str {
    match s {
        ItemState::Start => "start",
        ItemState::Done => "done",
        ItemState::Failed => "failed",
        ItemState::Skipped => "skipped",
    }
}

fn harness_state(s: HarnessState) -> &'static str {
    match s {
        HarnessState::Start => "start",
        HarnessState::Activity => "activity",
        HarnessState::End => "end",
    }
}

fn why(w: RetryWhy) -> &'static str {
    match w {
        RetryWhy::Flaky => "flaky",
        RetryWhy::Harness => "harness",
        RetryWhy::Upstream => "upstream",
    }
}

/// Adds `key` unless `value` is `None`, as `JSON.stringify` leaves out `undefined`.
fn put<T: serde::Serialize>(map: &mut Map<String, Value>, key: &str, value: &Option<T>) {
    if let Some(v) = value {
        map.insert(key.into(), json!(v));
    }
}

/// The event as 0.1.2's `LiveEvent` spelled it (the fields the tests read).
pub fn to_json(event: &RunEvent) -> Value {
    let mut m = Map::new();
    match event {
        RunEvent::Begin {
            command,
            branch,
            upstream: up,
            stages,
            items,
            links,
            harness,
            elapsed_ms,
            ..
        } => {
            m.insert("t".into(), json!("begin"));
            m.insert("command".into(), json!(command.as_str()));
            m.insert("branch".into(), json!(branch));
            m.insert("upstream".into(), upstream(up));
            m.insert(
                "stages".into(),
                json!(stages.iter().map(|s| s.as_str()).collect::<Vec<_>>()),
            );
            let items: Map<String, Value> = items
                .iter()
                .map(|(s, ids)| (s.as_str().to_string(), json!(ids)))
                .collect();
            m.insert("items".into(), Value::Object(items));
            m.insert("links".into(), json!(links));
            m.insert("harness".into(), json!(harness.map(|h| h.as_str())));
            m.insert("elapsedMs".into(), json!(elapsed_ms));
        }
        RunEvent::Stage {
            stage,
            state,
            summary,
            upstream: up,
            ms,
            links,
            ..
        } => {
            m.insert("t".into(), json!("stage"));
            m.insert("stage".into(), json!(stage.as_str()));
            m.insert("state".into(), json!(stage_state(*state)));
            put(&mut m, "summary", summary);
            if let Some(u) = up {
                m.insert("upstream".into(), upstream(u));
            }
            put(&mut m, "ms", ms);
            put(&mut m, "links", links);
        }
        RunEvent::Item {
            stage,
            id,
            state,
            outcome,
            detail,
            ms,
        } => {
            m.insert("t".into(), json!("item"));
            m.insert("stage".into(), json!(stage.as_str()));
            m.insert("id".into(), json!(id));
            m.insert("state".into(), json!(item_state(*state)));
            put(&mut m, "outcome", outcome);
            put(&mut m, "detail", detail);
            put(&mut m, "ms", ms);
        }
        RunEvent::Retry {
            stage,
            id,
            why: w,
            detail,
        } => {
            m.insert("t".into(), json!("retry"));
            m.insert("stage".into(), json!(stage.as_str()));
            m.insert("id".into(), json!(id));
            m.insert("why".into(), json!(why(*w)));
            m.insert("detail".into(), json!(detail));
        }
        RunEvent::Harness {
            state,
            stage,
            id,
            attempt,
            limit,
            files,
            text,
            ok,
            reason,
            ..
        } => {
            m.insert("t".into(), json!("harness"));
            m.insert("state".into(), json!(harness_state(*state)));
            m.insert("stage".into(), json!(stage.as_str()));
            m.insert("id".into(), json!(id));
            m.insert("attempt".into(), json!(attempt));
            m.insert("limit".into(), json!(limit));
            put(&mut m, "files", files);
            put(&mut m, "text", text);
            put(&mut m, "ok", ok);
            put(&mut m, "reason", reason);
        }
        RunEvent::Log { text } => {
            m.insert("t".into(), json!("log"));
            m.insert("text".into(), json!(text));
        }
        RunEvent::Estimate { .. } => {
            m.insert("t".into(), json!("estimate"));
        }
        RunEvent::AttributeProgress {
            step,
            phase,
            patch,
            other,
            index,
            total,
        } => {
            m.insert("t".into(), json!("attributeProgress"));
            m.insert("step".into(), json!(step));
            put(&mut m, "phase", &phase.map(|p| p.as_str()));
            put(&mut m, "patch", patch);
            put(&mut m, "other", other);
            put(&mut m, "index", index);
            put(&mut m, "total", total);
        }
        RunEvent::End {
            ok,
            code,
            headline,
            lines,
            report,
            active_ms,
            ..
        } => {
            m.insert("t".into(), json!("end"));
            m.insert("ok".into(), json!(ok));
            m.insert("code".into(), json!(code));
            m.insert("headline".into(), json!(headline));
            m.insert("lines".into(), json!(lines));
            put(&mut m, "report", report);
            put(&mut m, "activeMs", active_ms);
        }
    }
    Value::Object(m)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::live::events::{AttributePhase, Stage};

    #[test]
    fn events_are_written_one_json_object_per_line() {
        let dir = std::env::temp_dir().join(format!("debaser-event-log-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("events.jsonl");
        let _ = std::fs::remove_file(&path);
        let sink = file_sink(path.clone());
        sink(RunEvent::Item {
            stage: Stage::Merge,
            id: "left".into(),
            state: ItemState::Done,
            outcome: Some("merged".into()),
            detail: None,
            ms: None,
        });
        sink(RunEvent::Log { text: "x\n".into() });
        let text = std::fs::read_to_string(&path).unwrap();
        assert_eq!(
            text,
            "{\"t\":\"item\",\"stage\":\"merge\",\"id\":\"left\",\"state\":\"done\",\"outcome\":\"merged\"}\n\
             {\"t\":\"log\",\"text\":\"x\\n\"}\n"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn attribute_progress_is_logged_with_the_fields_it_has() {
        assert_eq!(
            to_json(&RunEvent::AttributeProgress {
                step: "test".into(),
                phase: Some(AttributePhase::Pair),
                patch: Some("#231".into()),
                other: Some("#228".into()),
                index: Some(2),
                total: Some(5),
            }),
            json!({
                "t": "attributeProgress",
                "step": "test",
                "phase": "pair",
                "patch": "#231",
                "other": "#228",
                "index": 2,
                "total": 5
            })
        );
        assert_eq!(
            to_json(&RunEvent::AttributeProgress {
                step: "test".into(),
                phase: None,
                patch: None,
                other: None,
                index: None,
                total: None,
            }),
            json!({ "t": "attributeProgress", "step": "test" })
        );
    }
}
