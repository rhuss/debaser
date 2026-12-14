//! Port of `tests/integration/live.test.ts`: the live view, the rollback
//! checklist and the terminal cards of a real run. 0.1.x drew its view inline
//! at a given size (`live: "inline"`); here the binary runs on a terminal of
//! 100x40 that takes colors (`With::live`), with the frames test hook.
//!
//! The tests that read the run's events off 0.1.x's in-process sink (`sink`)
//! read them from the file the test hook `DEBASER_TEST_EVENTS` writes, one
//! JSON object per event (`live::event_log`). Like 0.1.x's sink, the hook turns
//! the view off and leaves plain output alone.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;

use debaser::core::runstate::{HarnessCall, HarnessTask, save_run};
use debaser::git::snapshot::snapshot;
use debaser::live::term;
use serde_json::{Value, json};

use crate::common::*;

/// 0.1.x's tests checked `result.err == ""`: a run with a view prints nothing
/// beside it. On a terminal stdout and stderr arrive merged, so this checks
/// that no plain progress or error line (`debaser: …`) reached it.
fn nothing_beside_the_view(out: &str) {
    let plain: Vec<&str> = out.lines().filter(|l| l.starts_with("debaser: ")).collect();
    assert!(plain.is_empty(), "{plain:?}\n{out}");
}

/// A configured build of one own branch.
fn mine(w: &mut World) {
    branch(w, "mine", &[("mine.txt", "mine\n")]);
    configure(w, &["mine"], Extra::default());
}

#[test]
fn a_build_records_its_timings_and_the_next_one_has_history() {
    use debaser::timings::{Command, estimate, load_history};
    let mut w = world();
    mine(&mut w);
    assert_eq!(run(&mut w, &["build"]).code, 0);
    let first = load_history(&dir_of(&w)).runs;
    assert_eq!(first.len(), 1);
    assert_eq!((first[0].command, first[0].partial), (Command::Build, false));
    for key in ["fetch", "merge:mine", "step:typecheck", "step:test", "step:build"] {
        assert!(first[0].items.contains_key(key), "{key}: {:?}", first[0].items);
    }
    assert!(first[0].active_ms > 0);
    assert_eq!(run(&mut w, &["build"]).code, 0);
    let h = load_history(&dir_of(&w));
    assert_eq!(h.runs.len(), 2);
    let keys = ["fetch".to_string(), "merge:mine".to_string()];
    let e = estimate(&h, Command::Build, &keys, &Default::default(), 0);
    assert_eq!(e.last.as_ref(), Some(&h.runs[1]));
}

#[test]
fn rollback_on_a_terminal_shows_its_steps_and_ends_in_a_card() {
    let mut w = world();
    branch(&mut w, "left", &[("base.txt", "one\nLEFT\nthree\n")]);
    branch(&mut w, "right", &[("base.txt", "one\nRIGHT\nthree\n")]);
    configure(&w, &["left"], Extra::default());
    assert_eq!(run(&mut w, &["build"]).code, 0);
    let built = head(&w);
    configure(&w, &["left", "right"], Extra::default());
    assert_eq!(run(&mut w, &["build"]).code, 2);
    let result = run_with(&mut w, With::live(), &["rollback"]);
    assert_eq!(result.code, 0, "{}", result.all());
    assert_eq!(head(&w), built);
    let text = unpainted(&result.out);
    nothing_beside_the_view(&text);
    let short = &built[..7];
    assert!(text.contains("debaser rollback · debaser\n"), "{text}");
    for pattern in [
        format!(r"✓ undo +debaser back at {short}"),
        r"✓ artifact +dist/widget-custom restored".to_string(),
        r"✓ install +dependencies restored".to_string(),
        format!(r"✓ rolled back to debaser at {short}, as before the run( in \d+:\d\d)?\n"),
    ] {
        assert!(
            regex_lite::Regex::new(&pattern).unwrap().is_match(&text),
            "{pattern}\n{text}"
        );
    }
    // The install's output stays in its log, out of the view.
    assert!(!text.contains("debaser: restoring dependencies"), "{text}");
    assert!(result.out.ends_with(&term::restore()), "{:?}", result.out);
}

#[test]
fn an_error_before_the_run_began_ends_the_live_view_in_a_card() {
    let mut w = world();
    configure(&w, &[], Extra::default());
    let result = run_with(&mut w, With::live(), &["continue"]);
    assert_eq!(result.code, 1, "{}", result.all());
    let text = unpainted(&result.out);
    nothing_beside_the_view(&text);
    assert!(
        text.contains("✗ debaser continue: there is no stopped run to continue\n"),
        "{text}"
    );
    assert!(result.out.ends_with(&term::restore()), "{:?}", result.out);
}

#[test]
fn build_verbose_is_accepted_and_plain_output_is_unchanged() {
    let mut outputs = Vec::new();
    for args in [&["build"][..], &["build", "--verbose"]] {
        let mut w = world();
        mine(&mut w);
        let result = run(&mut w, args);
        assert_eq!(result.code, 0, "{}", result.all());
        let clone = w.clone.display().to_string();
        let stamp = regex_lite::Regex::new(r"\d{8}-\d{6}(-\d+)?").unwrap();
        let sha = regex_lite::Regex::new(r"\b[0-9a-f]{7,40}\b").unwrap();
        outputs.push(
            [&result.out, &result.err]
                .map(|text| {
                    let text = text.replace(&clone, "<clone>");
                    let text = stamp.replace_all(&text, "<stamp>");
                    sha.replace_all(&text, "<sha>").into_owned()
                })
                .to_vec(),
        );
    }
    assert_eq!(outputs[1], outputs[0]);
    assert!(outputs[0][1].contains("debaser: merging mine\n"), "{}", outputs[0][1]);
}

#[test]
fn a_live_build_prints_a_summary_card_that_points_at_the_report() {
    let mut w = world();
    mine(&mut w);
    let result = run_with(&mut w, With::live(), &["build"]);
    assert_eq!(result.code, 0, "{}", result.all());
    let out = unpainted(&result.out);
    nothing_beside_the_view(&out);
    assert!(result.out.contains("\x1b[?25l"));
    assert!(out.contains("debaser build"), "{out}");
    assert!(out.contains("✓ built dist/widget-custom"), "{out}");
    // The card wraps the long report path; without the spaces it reads as one.
    // Spec 013: its last line points at the details.
    let joined: String = out.split_whitespace().collect();
    let report =
        regex_lite::Regex::new(r"details/\S+/\.git/debaser/reports/\d{8}-\d{6}/report\.md·orrunwith--verbose").unwrap();
    assert!(report.is_match(&joined), "{out}");
    assert!(out.contains(" patches   ■ 1 merged"), "{out}");
    // Each merge is in the report and the plain output, not on the card.
    assert!(!out.contains("  merged mine "), "{out}");
    assert!(result.out.ends_with(&term::restore()), "{:?}", result.out);
}

#[test]
fn a_live_command_that_throws_ends_its_view_with_the_error() {
    let mut w = world();
    no_gh(&mut w);
    configure(&w, &["#99"], Extra::default());
    let result = run_with(&mut w, With::live(), &["build"]);
    assert_eq!(result.code, 1, "{}", result.all());
    let out = unpainted(&result.out);
    nothing_beside_the_view(&out);
    // The run had begun: its frame came first, the card with the error last.
    assert!(out.contains("debaser build"), "{out}");
    let error = regex_lite::Regex::new(r"✗ cannot fetch acme/widget#99: .* in \d+:\d\d\n").unwrap();
    assert!(error.is_match(&out), "{out}");
    assert!(result.out.ends_with(&term::restore()), "{:?}", result.out);
}

/// The history is written through a temporary file and renamed over
/// `timings.json`; 0.1.x's test blocked its fixed temporary name, the port's
/// carries the pid, so a directory at `timings.json` itself blocks the rename.
#[test]
fn a_timings_history_that_can_t_be_written_is_a_warning_and_the_run_keeps_its_outcome() {
    for live in [false, true] {
        let mut w = world();
        mine(&mut w);
        fs::create_dir_all(dir_of(&w).join("timings.json/blocked")).unwrap();
        let result = run_with(&mut w, if live { With::live() } else { With::default() }, &["build"]);
        assert_eq!(result.code, 0, "{}", result.all());
        let out = unpainted(&result.out);
        if live {
            nothing_beside_the_view(&out);
            assert!(out.contains("✓ built dist/widget-custom"), "{out}");
            let card = &out[out.rfind("✓ built").unwrap()..];
            // Spec 013: a collected warning is an item of the short ending.
            assert!(card.contains("   ! could not record timings: "), "{card}");
        } else {
            assert!(out.starts_with("debaser: built dist/widget-custom"), "{out}");
            let merged = format!("  merged mine {} about mine\n", &tip(&w, "mine").unwrap()[..7]);
            assert!(out.contains(&merged), "{out}");
            assert!(
                result.err.contains("debaser: warning: could not record timings: "),
                "{}",
                result.err
            );
        }
        assert!(state(&w).is_none());
    }
}

#[test]
fn a_live_run_shows_its_warnings_on_the_card() {
    let mut w = world();
    conflicting(&mut w);
    configure(
        &w,
        &["left", "right"],
        Extra::list(serde_json::json!({ "harness": { "command": ["/nonexistent/harness", "{prompt_file}"] } })),
    );
    let result = run_with(&mut w, With::live(), &["build"]);
    assert_eq!(result.code, 2, "{}", result.all());
    let out = unpainted(&result.out);
    nothing_beside_the_view(&out);
    let card = &out[out.rfind("✗ stopped after").expect("the stop card")..];
    assert!(
        card.contains("  warning: harness /nonexistent/harness is not executable; continuing without it\n"),
        "{card}"
    );
    assert!(card.contains("  Conflicts    right: base.txt"), "{card}");
}

// --- the run's events (0.1.x's `sink`) -------------------------------------

/// A run whose events go to `<root>/<name>.events`, and that file.
fn with_events(w: &World, name: &str) -> (With, PathBuf) {
    let path = w.root.join(format!("{name}.events"));
    let _ = fs::remove_file(&path);
    let with = With {
        env: vec![("DEBASER_TEST_EVENTS".into(), path.display().to_string())],
        ..Default::default()
    };
    (with, path)
}

/// The events a run wrote (none when it wrote no file).
fn read_events(path: &Path) -> Vec<Value> {
    fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap_or_else(|e| panic!("{l}: {e}")))
        .collect()
}

fn s<'a>(e: &'a Value, key: &str) -> &'a str {
    e[key].as_str().unwrap_or("")
}

/// 0.1.x's `eventWords`: each event as a short phrase.
fn words(events: &[Value]) -> Vec<String> {
    events
        .iter()
        .map(|e| match s(e, "t") {
            "stage" => format!("stage {} {}", s(e, "stage"), s(e, "state")),
            "item" => {
                let outcome = e["outcome"].as_str().map(|o| format!(" {o}")).unwrap_or_default();
                format!("item {} {} {}{outcome}", s(e, "stage"), s(e, "id"), s(e, "state"))
            }
            "harness" if s(e, "state") == "end" => format!("harness end ok:{}", e["ok"]),
            "harness" => format!("harness {}", s(e, "state")),
            "retry" => format!("retry {}", s(e, "why")),
            "end" => format!("end ok:{}", e["ok"]),
            t => t.to_string(),
        })
        .collect()
}

/// 0.1.x's `inOrder`: whether `want` appears in `words` in order, other words
/// in between; `None` when it does.
fn in_order(words: &[String], want: &[&str]) -> Option<String> {
    let mut i = 0;
    for word in words {
        if i < want.len() && word == want[i] {
            i += 1;
        }
    }
    (i < want.len()).then(|| {
        let after = if i == 0 { "the start" } else { want[i - 1] };
        format!("missing {} after {after} in {words:?}", want[i])
    })
}

/// The first event with all of `fields`.
fn find(events: &[Value], fields: Value) -> &Value {
    let fields = fields.as_object().unwrap();
    events
        .iter()
        .find(|e| fields.iter().all(|(k, v)| &e[k] == v))
        .unwrap_or_else(|| panic!("no event with {fields:?} in {events:#?}"))
}

/// Resolves `conflicting`'s conflict by taking the right side.
fn take_right(w: &World) {
    git(w, &w.clone, &["checkout", "-q", "--theirs", "base.txt"]);
    git(w, &w.clone, &["add", "base.txt"]);
}

/// A run killed during harness call `call` (`interruptHarness`): no stop, the call in progress.
fn interrupt_harness(w: &World, call: HarnessCall) {
    let mut st = state(w).expect("a stopped run");
    st.stop = None;
    st.harness.current = Some(call);
    save_run(&dir_of(w), &st).unwrap();
}

fn harness_call(w: &World, kind: HarnessTask) -> HarnessCall {
    HarnessCall {
        kind,
        patch: None,
        step: None,
        attempt: 1,
        head: head(w),
        snapshot: snapshot(&w.clone),
        files: None,
        log: None,
    }
}

#[test]
fn a_build_signals_stages_items_and_the_end() {
    let mut w = world();
    conflicting(&mut w);
    let tried = w.root.join("flaky-tried");
    let flaky = format!("test -f \"{0}\" || {{ touch \"{0}\"; false; }}", tried.display());
    let h = stub_harness(&w, take_theirs());
    configure(
        &w,
        &["left", "right"],
        Extra {
            recipe: Some(with_step("typecheck", &["sh", "-c", &flaky])),
            ..Extra::list(json!({ "harness": { "command": h.command() } }))
        },
    );
    let (with, path) = with_events(&w, "build");
    let result = run_with(&mut w, with, &["build"]);
    assert_eq!(result.code, 0, "{}", result.all());
    let events = read_events(&path);
    let words = words(&events);
    let missing = in_order(
        &words,
        &[
            "begin",
            "stage fetch start",
            "stage fetch done",
            "stage merge start",
            "item merge left done merged",
            "item merge right start",
            "harness start",
            "harness end ok:true",
            "item merge right done agent-resolved",
            "stage merge done",
            "stage verify start",
            "retry flaky",
            "item verify typecheck done flaky",
            "stage verify done",
            "end ok:true",
        ],
    );
    assert_eq!(missing, None);
    assert_eq!(words.iter().filter(|w| *w == "begin").count(), 1);
    assert_eq!(words.last().map(String::as_str), Some("end ok:true"));
    let begin = &events[0];
    assert_eq!(s(begin, "t"), "begin");
    assert_eq!(s(begin, "command"), "build");
    assert_eq!(s(begin, "branch"), "debaser");
    assert_eq!(begin["stages"], json!(["fetch", "merge", "verify", "accept"]));
    // 0.1.x's toMatchObject: these keys, others (an empty `accept`) allowed.
    assert_eq!(begin["items"]["merge"], json!(["left", "right"]));
    assert_eq!(
        begin["items"]["verify"],
        json!(["install", "typecheck", "test", "build"])
    );
    assert_eq!(begin["harness"], Value::Null);
    let fetched = find(&events, json!({ "t": "stage", "stage": "fetch", "state": "done" }));
    assert_eq!(s(&fetched["upstream"], "name"), "upstream/main");
    assert_eq!(
        s(&fetched["upstream"], "tip"),
        git(&w, &w.clone, &["rev-parse", "upstream/main"])
    );
    let end = events.last().unwrap();
    let outcome: Vec<&str> = result.out.trim_end().split('\n').collect();
    assert_eq!(
        s(end, "headline"),
        outcome[0].strip_prefix("debaser: ").unwrap_or(outcome[0])
    );
    assert_eq!(end["lines"], json!(outcome[1..]));
    let report = s(end, "report");
    assert!(report.ends_with("/report.md"), "{report}");
    assert!(end["activeMs"].as_u64().is_some(), "{end}");
    assert!(result.out.contains(&format!("  report: {report}\n")), "{}", result.out);
}

#[test]
fn a_build_prints_the_same_with_and_without_a_sink() {
    let mut outputs = Vec::new();
    for sink in [false, true] {
        let mut w = world();
        conflicting(&mut w);
        let h = stub_harness(&w, take_theirs());
        configure(
            &w,
            &["left", "right"],
            Extra::list(json!({ "harness": { "command": h.command() } })),
        );
        let (with, path) = with_events(&w, "build");
        let result = run_with(&mut w, if sink { with } else { With::default() }, &["build"]);
        assert_eq!(result.code, 0, "{}", result.all());
        assert_eq!(path.exists(), sink);
        let clone = w.clone.display().to_string();
        let stamp = regex_lite::Regex::new(r"\d{8}-\d{6}(-\d+)?").unwrap();
        let sha = regex_lite::Regex::new(r"\b[0-9a-f]{7,40}\b").unwrap();
        outputs.push(
            [&result.out, &result.err]
                .map(|text| {
                    let text = text.replace(&clone, "<clone>");
                    let text = stamp.replace_all(&text, "<stamp>");
                    sha.replace_all(&text, "<sha>").into_owned()
                })
                .to_vec(),
        );
    }
    assert_eq!(outputs[1], outputs[0]);
}

#[test]
fn a_stopped_run_signals_the_stop_and_continue_replays_it_first() {
    let mut w = world();
    conflicting(&mut w);
    configure(&w, &["left", "right"], Extra::default());
    let (with, path) = with_events(&w, "build");
    let stopped = run_with(&mut w, with, &["build"]);
    assert_eq!(stopped.code, 2, "{}", stopped.all());
    let events = read_events(&path);
    let missing = in_order(
        &words(&events),
        &[
            "item merge left done merged",
            "item merge right failed stopped",
            "end ok:false",
        ],
    );
    assert_eq!(missing, None);
    let end = events.last().unwrap();
    assert_eq!(
        (s(end, "t"), &end["ok"], &end["code"], s(end, "headline")),
        ("end", &json!(false), &json!(2), "stopped: merge conflict in right")
    );
    take_right(&w);
    let (with, path) = with_events(&w, "continue");
    let again = run_with(&mut w, with, &["continue"]);
    assert_eq!(again.code, 0, "{}", again.all());
    let again = read_events(&path);
    let next = words(&again);
    assert_eq!(next[0], "begin");
    assert_eq!(s(&again[0], "command"), "continue");
    let missing = in_order(
        &next,
        &[
            "begin",
            "stage fetch done",
            "item merge left done merged",
            "item merge right start",
            "item merge right done user-resolved",
            "stage merge done",
            "stage verify done",
            "end ok:true",
        ],
    );
    assert_eq!(missing, None);
}

#[test]
fn a_rebase_run_signals_its_branches() {
    let mut w = world();
    branch(&mut w, "mine", &[("mine.txt", "mine\n")]);
    upstream_moves(&mut w, &[("up.txt", "up\n")]);
    configure_own(&w, &["mine"], Extra::default());
    let (with, path) = with_events(&w, "rebase");
    let result = run_with(&mut w, with, &["rebase"]);
    assert_eq!(result.code, 0, "{}", result.all());
    let events = read_events(&path);
    let missing = in_order(
        &words(&events),
        &[
            "begin",
            "stage fetch start",
            "stage fetch done",
            "stage rebase start",
            "item rebase mine start",
            "item rebase mine done rebased",
            "stage rebase done",
            "end ok:true",
        ],
    );
    assert_eq!(missing, None);
    assert_eq!(s(&events[0], "command"), "rebase");
    assert_eq!(events[0]["stages"], json!(["fetch", "rebase"]));
}

#[test]
fn a_builds_rebase_phase_signals_its_branches_and_harness_calls() {
    let mut w = world();
    branch(&mut w, "clean", &[("clean.txt", "clean\n")]);
    let stale = conflicting_line("STALE");
    branch(&mut w, "stale", &[("base.txt", &stale)]);
    let up = conflicting_line("UPSTREAM");
    upstream_moves(&mut w, &[("base.txt", &up)]);
    let h = stub_harness(&w, take_theirs());
    configure_own(
        &w,
        &["clean", "stale"],
        Extra::list(json!({ "harness": { "command": h.command() } })),
    );
    let (with, path) = with_events(&w, "build");
    let result = run_with(&mut w, with, &["build"]);
    assert_eq!(result.code, 0, "{}", result.all());
    let events = read_events(&path);
    assert_eq!(
        events[0]["stages"],
        json!(["fetch", "rebase", "merge", "verify", "accept"])
    );
    let missing = in_order(
        &words(&events),
        &[
            "stage fetch done",
            "stage rebase start",
            "item rebase stale start",
            "harness start",
            "harness end ok:true",
            "item rebase stale done rebased",
            "stage rebase done",
            "stage merge start",
        ],
    );
    assert_eq!(missing, None);
    let call = find(&events, json!({ "t": "harness", "state": "start" }));
    assert_eq!(
        (s(call, "stage"), s(call, "id"), &call["files"]),
        ("rebase", "stale", &json!(["base.txt"]))
    );
    let done = find(&events, json!({ "t": "stage", "stage": "rebase", "state": "done" }));
    assert_eq!(s(done, "summary"), "2 rebased");
}

#[test]
fn step_names_link_to_their_logs_in_a_run_and_in_its_continue() {
    let mut w = world();
    conflicting(&mut w);
    configure(&w, &["left", "right"], Extra::default());
    let (with, path) = with_events(&w, "build");
    assert_eq!(run_with(&mut w, with, &["build"]).code, 2);
    let steps = Path::new(&state(&w).expect("a stopped run").report_dir).join("steps");
    take_right(&w);
    let (with, _) = with_events(&w, "build");
    // Both runs write to one file, as 0.1.x's test pushed both into one list.
    let with = With {
        env: vec![("DEBASER_TEST_EVENTS".into(), path.display().to_string())],
        ..with
    };
    assert_eq!(run_with(&mut w, with, &["continue"]).code, 0);
    let events = read_events(&path);
    let logs: serde_json::Map<String, Value> = ["install", "typecheck", "test", "build"]
        .iter()
        .map(|step| {
            let log = steps.join(format!("{step}.log"));
            (step.to_string(), json!(format!("file://{}", log.display())))
        })
        .collect();
    let logs = Value::Object(logs);
    let begin = find(&events, json!({ "t": "begin", "command": "continue" }));
    assert_eq!(begin["links"], logs);
    let verify = events
        .iter()
        .find(|e| {
            s(e, "t") == "stage" && s(e, "stage") == "verify" && s(e, "state") == "start" && e.get("links").is_some()
        })
        .unwrap_or_else(|| panic!("no verify start with links in {events:#?}"));
    assert_eq!(verify["links"], logs);
}

#[test]
fn continue_shows_the_earlier_progress() {
    let mut w = world();
    conflicting(&mut w);
    branch(&mut w, "first", &[("first.txt", "first\n")]);
    configure(&w, &["first", "left", "right"], Extra::default());
    assert_eq!(run(&mut w, &["build"]).code, 2);
    take_right(&w);
    let (with, path) = with_events(&w, "continue");
    assert_eq!(run_with(&mut w, with, &["continue"]).code, 0);
    let words = words(&read_events(&path));
    assert_eq!(
        words[..6],
        [
            "begin",
            "stage fetch start",
            "stage fetch done",
            "stage merge start",
            "item merge first done merged",
            "item merge left done merged",
        ]
    );
}

#[test]
fn a_continue_that_stops_again_before_going_on_ends_its_item_as_stopped() {
    let stops_of = |events: &[Value]| -> Vec<String> {
        let item = regex_lite::Regex::new(r"^item .* (start|failed)").unwrap();
        words(events)
            .into_iter()
            .filter(|w| item.is_match(w) || w.starts_with("end"))
            .collect()
    };
    let last = |v: Vec<String>, n: usize| v[v.len().saturating_sub(n)..].to_vec();

    // Merge conflicts still unresolved.
    let mut w = world();
    conflicting(&mut w);
    configure(&w, &["left", "right"], Extra::default());
    assert_eq!(run(&mut w, &["build"]).code, 2);
    let (with, path) = with_events(&w, "continue");
    assert_eq!(run_with(&mut w, with, &["continue"]).code, 2);
    assert_eq!(
        last(stops_of(&read_events(&path)), 3),
        [
            "item merge right start",
            "item merge right failed stopped",
            "end ok:false"
        ]
    );

    // An interrupted harness fix that changed nothing.
    let mut fix = world();
    branch(&mut fix, "bad", &[("bad.txt", "BROKEN\n")]);
    configure(&fix, &["bad"], Extra::default());
    assert_eq!(run(&mut fix, &["build"]).code, 3);
    let log = Path::new(&state(&fix).expect("a stopped run").report_dir).join("steps/typecheck.log");
    interrupt_harness(
        &fix,
        HarnessCall {
            step: Some("typecheck".into()),
            log: Some(log.display().to_string()),
            ..harness_call(&fix, HarnessTask::Check)
        },
    );
    let (with, path) = with_events(&fix, "continue");
    assert_eq!(run_with(&mut fix, with, &["continue"]).code, 3);
    assert_eq!(
        last(stops_of(&read_events(&path)), 3),
        [
            "item verify typecheck start",
            "item verify typecheck failed failed",
            "end ok:false"
        ]
    );

    // An interrupted harness resolution that fails the checks.
    let mut conflict = world();
    conflicting(&mut conflict);
    configure(&conflict, &["left", "right"], Extra::default());
    assert_eq!(run(&mut conflict, &["build"]).code, 2);
    interrupt_harness(
        &conflict,
        HarnessCall {
            patch: Some("right".into()),
            files: Some(vec!["base.txt".into()]),
            ..harness_call(&conflict, HarnessTask::Conflict)
        },
    );
    let (with, path) = with_events(&conflict, "continue");
    assert_eq!(run_with(&mut conflict, with, &["continue"]).code, 2);
    assert_eq!(
        last(stops_of(&read_events(&path)), 2),
        ["item merge right failed stopped", "end ok:false"]
    );
}

/// 0.1.x's test moved its clock an hour while the push question waited. The
/// binary's test clock only moves per event, so this run takes the real
/// clock instead, and the answer is typed once the question is on the terminal
/// and it was quiet for at least 400 ms: the recorded active time must leave
/// that wait out.
#[test]
fn a_rebase_run_records_its_timings_without_the_wait_for_the_push_answer() {
    use debaser::timings::{Command, load_history};
    let mut w = world();
    branch(&mut w, "mine", &[("mine.txt", "mine\n")]);
    git(&w, &w.clone, &["push", "-q", "origin", "mine"]);
    upstream_moves(&mut w, &[("up.txt", "up\n")]);
    configure_own(&w, &["mine"], Extra::default());
    let with = With {
        env: vec![("DEBASER_TEST_CLOCK".into(), String::new())],
        answer_after: Some("[y/N]".into()),
        ..With::answers(&["y"])
    };
    let started = Instant::now();
    let result = run_with(&mut w, with, &["rebase"]);
    let wall = started.elapsed().as_millis() as u64;
    assert_eq!(result.code, 0, "{}", result.all());
    assert!(result.out.contains("Force-push 1 rebased branch"), "{}", result.out);
    let runs = load_history(&dir_of(&w)).runs;
    assert_eq!(runs.len(), 1);
    assert_eq!((runs[0].command, runs[0].partial), (Command::Rebase, false));
    // Items are saved sorted (parity-notes Run 3, T027), not in run order.
    assert_eq!(
        runs[0].items.keys().collect::<Vec<_>>(),
        ["fetch", "push", "rebase:mine"]
    );
    assert!(
        runs[0].active_ms + 400 <= wall,
        "active {} ms of a {wall} ms run that waited at least 400 ms for its answer",
        runs[0].active_ms
    );
}

#[test]
fn an_after_build_stage_is_planned_only_for_a_non_empty_after_build_in_a_build_and_its_replay() {
    let stages_of = |events: &[Value]| -> Vec<String> {
        events
            .iter()
            .filter(|e| s(e, "t") == "begin")
            .flat_map(|e| e["stages"].as_array().cloned().unwrap_or_default())
            .map(|v| v.as_str().unwrap_or("").to_string())
            .collect()
    };
    for (after, planned) in [(vec!["true".to_string()], true), (Vec::new(), false)] {
        let mut w = world();
        conflicting(&mut w);
        let recipe = StubRecipe {
            after_install: Some(after),
            ..stub_recipe()
        };
        configure(&w, &["left", "right"], Extra::recipe(recipe));
        let (with, path) = with_events(&w, "build");
        assert_eq!(run_with(&mut w, with, &["build"]).code, 2);
        assert_eq!(
            stages_of(&read_events(&path)).contains(&"after-build".to_string()),
            planned
        );
        take_right(&w);
        let (with, path) = with_events(&w, "continue");
        assert_eq!(run_with(&mut w, with, &["continue"]).code, 0);
        let resumed = read_events(&path);
        assert_eq!(resumed.first().map(|e| s(e, "t")), Some("begin"));
        assert_eq!(stages_of(&resumed).contains(&"after-build".to_string()), planned);
    }
}

// --- spec 013: the short ending ---------------------------------------------

/// The card's lines after its counts.
fn after_counts(out: &str) -> &str {
    let card = &out[out.rfind("✗ built").expect("the card")..];
    let at = card.find(" branches  ").expect("the counts");
    &card[at..]
}

/// Spec 013, US1: a live build whose pushes are all refused for one reason
/// ends in one `✗` item that counts the branches and names `debaser push`,
/// a done line for the move, and the details line; no log path, no undo and
/// no full commit id after the counts.
#[test]
fn a_live_build_whose_pushes_are_refused_ends_briefly_with_one_item_per_reason() {
    let mut w = refusing_world();
    let result = run_with(&mut w, With::live(), &["build", "--rebase", "all", "--push"]);
    assert_eq!(result.code, 1, "{}", result.all());
    let out = unpainted(&result.out);
    nothing_beside_the_view(&out);
    let end = after_counts(&out);
    assert!(end.contains(" ✗ needs you\n"), "{end}");
    let joined: String = end.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        joined.contains(
            "✗ 2 pushes to origin failed: ! [remote rejected] <branch> -> <branch> (pre-receive hook declined)"
        ),
        "{end}"
    );
    assert!(end.contains("\n       debaser push\n"), "{end}");
    assert!(
        end.contains(" ✓ done for you\n   1 older copy moved to origin's copy\n"),
        "{end}"
    );
    assert!(joined.contains("details "), "{end}");
    assert!(joined.contains("· or run with --verbose"), "{end}");
    assert!(!end.contains("push.log") && !end.contains("undo"), "{end}");
    let hex40 = regex_lite::Regex::new(r"\b[0-9a-f]{40}\b").unwrap();
    assert!(!hex40.is_match(end), "{end}");
    // `--verbose`: the details after the counts instead.
    let mut w = refusing_world();
    let result = run_with(
        &mut w,
        With::live(),
        &["build", "--rebase", "all", "--push", "--verbose"],
    );
    assert_eq!(result.code, 1, "{}", result.all());
    let out = unpainted(&result.out);
    let end = after_counts(&out);
    assert!(!end.contains("needs you"), "{end}");
    assert!(end.contains("\n  retry: debaser push two\n"), "{end}");
    assert!(end.contains("\n  retry: debaser push debaser\n"), "{end}");
    let report = read(latest(&w).join("report.md"));
    assert!(report.contains("\n## Pushes\n"), "{report}");
}

/// Spec 013, FR-001: `--verbose` belongs to the invocation, so `continue
/// --verbose` of a run started without it ends in the details, and a plain
/// `continue` in the short ending.
#[test]
fn continue_verbose_ends_in_the_details_of_a_run_started_without_it() {
    for verbose in [false, true] {
        let mut w = world();
        conflicting(&mut w);
        configure(&w, &["left", "right"], Extra::default());
        assert_eq!(run_with(&mut w, With::live(), &["build"]).code, 2);
        take_right(&w);
        let args: &[&str] = if verbose {
            &["continue", "--verbose"]
        } else {
            &["continue"]
        };
        let result = run_with(&mut w, With::live(), args);
        assert_eq!(result.code, 0, "{}", result.all());
        let out = unpainted(&result.out);
        let card = &out[out.rfind("✓ built").expect("the card")..];
        if verbose {
            assert!(!card.contains(" details   "), "{card}");
            assert!(card.contains("  merged left "), "{card}");
        } else {
            assert!(card.contains(" details   "), "{card}");
            assert!(!card.contains("  merged left "), "{card}");
        }
    }
}

/// SC-004: on a terminal every PR carries its link and cyan, an own branch
/// its blue (the test world's origin is a local path: no page); without a
/// terminal, and with `--json` on one, no escape code; `report.md` links
/// the PR in Markdown.
#[test]
fn names_are_colored_and_linked_on_a_terminal_and_plain_elsewhere() {
    let mut w = world();
    pull_request(&mut w, "acme/widget", 12, &[("pr.txt", "pr\n")]);
    stub_gh(&mut w, vec![("acme/widget#12", gh("OPEN", "a pr"))]);
    branch(&mut w, "mine", &[("mine.txt", "mine\n")]);
    configure(&w, &["#12", "mine"], Extra::default());
    let page = "\x1b]8;;https://github.com/acme/widget/pull/12\x1b\\";
    // What a run writes to files never holds an escape code, raw or as JSON's `\u001b`.
    let clean = |text: &str, what: &str| {
        assert!(!text.contains('\x1b') && !text.contains("\\u001b"), "{what}: {text:?}");
    };
    for args in [&["status"][..], &["list"], &["build"]] {
        let r = run_with(&mut w, With::live(), args);
        assert_eq!(r.code, 0, "{args:?}: {}", r.all());
        assert!(r.out.contains(page), "{args:?}: {:?}", r.out);
        assert!(r.out.contains("\x1b[36m"), "{args:?}: {:?}", r.out);
        assert!(r.out.contains("\x1b[34mmine"), "{args:?}: {:?}", r.out);
        assert!(
            !r.out.contains("\x1b]8;;https://github.com/me/widget/tree/mine"),
            "{args:?}"
        );
        if args == ["build"] {
            let report = read(latest(&w).join("report.md"));
            clean(&report, "report.md of a live build");
            assert!(
                report.contains("[acme/widget#12](https://github.com/acme/widget/pull/12)"),
                "{report}"
            );
            clean(&read(latest(&w).join("result.json")), "result.json of a live build");
        }
    }
    for args in [&["status"][..], &["list"], &["build"], &["push"]] {
        let r = run(&mut w, args);
        assert!(
            !r.out.contains('\x1b') && !r.err.contains('\x1b'),
            "{args:?}: {}",
            r.all()
        );
    }
    // `--json` on a terminal: the details on stderr and the JSON, both plain.
    let json = run_with(&mut w, With::live(), &["build", "--json"]);
    assert_eq!(json.code, 0, "{}", json.all());
    clean(&json.out, "build --json on a terminal");
    let report = read(latest(&w).join("report.md"));
    assert!(
        report.contains("[acme/widget#12](https://github.com/acme/widget/pull/12)"),
        "{report}"
    );
}

/// FR-005a: the short ending never leaves out a failure: a failed
/// after-build command of a build that exits 0, and a branch the harness
/// could not fix in a `rebase` run, are `✗` items of the card.
#[test]
fn a_live_ending_names_a_failed_after_build_command_and_a_branch_it_could_not_rebase() {
    let ending = |result: &Run| -> String {
        let out = unpainted(&result.out);
        let at = out.rfind(" needs you").expect("the needs-you section");
        out[at..].split_whitespace().collect::<Vec<_>>().join(" ")
    };
    // A no to the push question each run asks on a terminal.
    let live_no = || With {
        answers: Some(vec!["n".into()]),
        ..With::live()
    };
    let mut w = crate::push::harness_world("echo new > mine.txt", Some("exit 1"));
    let built = run_with(&mut w, live_no(), &["build", "--rebase", "all"]);
    assert_eq!(built.code, 0, "{}", built.all());
    let end = ending(&built);
    assert!(
        end.starts_with("needs you ✗ the after-build command failed; the build itself succeeded"),
        "{end}"
    );
    let mut w = crate::push::harness_world("true", None);
    let rebased = run_with(&mut w, live_no(), &["rebase"]);
    assert_eq!(rebased.code, 0, "{}", rebased.all());
    let end = ending(&rebased);
    assert!(
        end.contains("✗ mine was not rebased: test fails on the rebased branch"),
        "{end}"
    );
}
