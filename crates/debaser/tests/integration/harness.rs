//! Port of `tests/integration/harness.test.ts` (see main.rs).
//!
//! The parity scenarios `harness-*` and `stop-harness-*` compare the output,
//! the report and the prompt files of most of these runs with 0.1.x; the tests
//! here check what they cannot see: commits and their trailers, the working
//! tree, the run state, logs, the harness's arguments and environment, and
//! how often the harness was called.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant, SystemTime};

use debaser::core::runstate::{HarnessCall, HarnessTask, save_run};
use debaser::git::snapshot::snapshot;
use regex_lite::Regex;
use serde_json::{Value, json};

use crate::common::*;

/// The patch list's `harness` with `h`'s command and `more` keys, and the
/// stub recipe.
fn harnessed(h: &Harness, more: Value) -> Extra {
    Extra::list(json!({ "harness": h.config(more) }))
}

/// `harnessed` with `recipe` as the local recipe.
fn harnessed_with(h: &Harness, more: Value, recipe: StubRecipe) -> Extra {
    Extra {
        recipe: Some(recipe),
        ..harnessed(h, more)
    }
}

/// A recipe of `steps` alone: no dependency step, no artifact.
fn only_steps(steps: Vec<StubStep>) -> StubRecipe {
    StubRecipe {
        steps,
        artifact: None,
        dependencies: None,
        ..StubRecipe::default()
    }
}

/// The message of the commit `rev` names in the clone.
fn message(w: &World, rev: &str) -> String {
    git(w, &w.clone, &["log", "-1", "--format=%B", rev])
}

/// A harness call of `kind` at attempt 1 from the current head and tree.
fn call(w: &World, kind: HarnessTask) -> HarnessCall {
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

/// Leaves the stopped run as a run killed during harness call `call` leaves
/// it (`interruptHarness`): no stop, the call in progress.
fn interrupt_harness(w: &World, call: HarnessCall) {
    let mut s = state(w).expect("a stopped run");
    s.stop = None;
    s.harness.current = Some(call);
    save_run(&dir_of(w), &s).unwrap();
}

/// A run killed while the harness resolved the conflict in `patch`.
fn interrupt_conflict(w: &World, patch: &str, files: &[&str]) {
    interrupt_harness(
        w,
        HarnessCall {
            patch: Some(patch.into()),
            files: Some(files.iter().map(|f| f.to_string()).collect()),
            ..call(w, HarnessTask::Conflict)
        },
    );
}

/// A run killed while the harness fixed `step`, whose failure is in `log`.
fn interrupt_check(w: &World, step: &str, log: &Path) {
    interrupt_harness(
        w,
        HarnessCall {
            step: Some(step.into()),
            log: Some(log.display().to_string()),
            ..call(w, HarnessTask::Check)
        },
    );
}

/// The failure log of `step` in the stopped run's report.
fn step_log(w: &World, step: &str) -> PathBuf {
    let s = state(w).expect("a stopped run");
    Path::new(&s.report_dir).join("steps").join(format!("{step}.log"))
}

/// The output, report and prompt are `harness-conflict-resolved`'s.
#[test]
fn a_harness_resolution_that_passes_the_checks_is_committed_with_a_trailer() {
    let mut w = world();
    conflicting(&mut w);
    let h = stub_harness(
        &w,
        &format!(
            "cp \"$1\" \"$(dirname \"$0\")/prompt-file\"; echo \"$DEBASER_PROMPT\" > \"$(dirname \"$0\")/prompt-env\"; cat > \"$(dirname \"$0\")/stdin\"; echo \"$DEBASER_TASK\" > \"$(dirname \"$0\")/kind\"; cp .git/debaser/run.json \"$(dirname \"$0\")/run.json\"\n{}",
            take_theirs()
        ),
    );
    configure(&w, &["left", "right"], harnessed(&h, json!({})));
    let result = run(&mut w, &["build"]);
    assert_eq!(result.code, 0, "{}", result.all());
    assert_eq!(h.calls(), 1);
    assert_eq!(read(w.clone.join("base.txt")), "one\nRIGHT\nthree\n");
    assert_eq!(
        message(&w, "HEAD^{/Merge right}"),
        "Merge right: about right\n\nResolved-By: harness"
    );
    let prompt = read(h.bin.join("prompt-file"));
    // The prompt is a file named in the command and in DEBASER_PROMPT; stdin is closed.
    assert_eq!(read(h.bin.join("stdin")), "");
    assert_eq!(read(read(h.bin.join("prompt-env")).trim()), prompt);
    assert_eq!(read(h.bin.join("kind")), "conflict\n");
    // While it ran, the run recorded the call; afterwards the run is gone.
    let during: Value = serde_json::from_str(&read(h.bin.join("run.json"))).unwrap();
    let current = &during["harness"]["current"];
    assert_eq!(
        [
            &current["kind"],
            &current["patch"],
            &current["attempt"],
            &current["files"]
        ],
        [&json!("conflict"), &json!("right"), &json!(1), &json!(["base.txt"])],
        "{during}"
    );
    assert!(state(&w).is_none());
    assert!(prompt.contains("- Patch: right\n"), "{prompt}");
    assert!(
        result.out.contains("agent resolved the conflict in right"),
        "{}",
        result.out
    );
}

/// Each rejection case of the TypeScript test: in `w`, the harness runs
/// `body` with `limits`, and every attempt is rejected for `why`.
fn rejected_until_attempts_run_out(w: &mut World, body: &str, limits: Value, why: &str) {
    conflicting(w);
    let h = stub_harness(w, body);
    let mut more = json!({ "attempts": 2 });
    for (k, v) in limits.as_object().unwrap() {
        more[k] = v.clone();
    }
    configure(w, &["left", "right"], harnessed(&h, more));
    let result = run(w, &["build"]);
    let s = state(w).expect("a stopped run");
    // Rejected for the reason the case is about, not some other one.
    let reasons: Vec<String> = s
        .harness
        .uses
        .iter()
        .map(|u| u.reason.clone().unwrap_or_default())
        .collect();
    assert_eq!(reasons.len(), 2, "{reasons:?}");
    assert!(reasons.iter().all(|r| r.contains(why)), "{reasons:?}");
    assert_eq!(result.code, 5, "{}", result.all());
    assert_eq!(h.calls(), 2);
    assert!(result.out.contains("rollback"), "{}", result.out);
    // The conflict is back in place for the user.
    assert_eq!(
        git(w, &w.clone, &["diff", "--name-only", "--diff-filter=U"]),
        "base.txt"
    );
    assert_eq!(read(w.clone.join("package.json")), "{}\n");
    assert_eq!(s.phase.name(), "merge");
}

/// The output and report are `harness-reject-markers`'s.
#[test]
fn harness_resolutions_with_markers_are_rejected_until_attempts_run_out() {
    rejected_until_attempts_run_out(&mut world(), "true", json!({}), "conflict markers remain in base.txt");
}

/// The output and report are `harness-reject-extra-edit`'s.
#[test]
fn harness_resolutions_with_extra_edits_are_rejected_until_attempts_run_out() {
    rejected_until_attempts_run_out(
        &mut world(),
        &format!("{}\necho changed > package.json", take_theirs()),
        json!({}),
        "outside the conflict: package.json",
    );
}

/// The output and report are `harness-reject-commit`'s.
#[test]
fn harness_resolutions_that_commit_are_rejected_until_attempts_run_out() {
    rejected_until_attempts_run_out(
        &mut world(),
        &format!("{}\ngit add -A && git commit -q -m mine", take_theirs()),
        json!({}),
        "it committed",
    );
}

/// The output and report are `harness-reject-timeout`'s. The TypeScript test
/// timed the whole build (two 10 s sleeps in under 15 s), but with many builds
/// in parallel a build alone can take that long. Instead each call leaves a
/// file (with a shell builtin, so even a slow machine gets to it within the
/// timeout) and sleeps 60 s; the second call must start, and the build end,
/// well before a sleep could.
#[test]
fn harness_resolutions_that_time_out_are_rejected_until_attempts_run_out() {
    let mut w = world();
    let marks = w.root.join("starts");
    fs::create_dir_all(&marks).unwrap();
    let body = format!(": > \"{}/$$\"\nexec sleep 60", marks.display());
    rejected_until_attempts_run_out(&mut w, &body, json!({ "timeout": 1 }), "timed out after 1s");
    let ended = SystemTime::now();
    let mut starts: Vec<SystemTime> = fs::read_dir(&marks)
        .unwrap()
        .map(|e| e.unwrap().metadata().unwrap().modified().unwrap())
        .collect();
    starts.sort();
    assert_eq!(starts.len(), 2, "{starts:?}");
    let bound = Duration::from_secs(45);
    assert!(starts[1].duration_since(starts[0]).unwrap() < bound, "{starts:?}");
    assert!(ended.duration_since(starts[1]).unwrap() < bound, "{starts:?} {ended:?}");
}

/// The conflict half is `harness-not-executable`.
#[test]
fn a_harness_that_cant_be_run_is_a_warning_and_a_failing_step_stops_as_without_one() {
    let mut w = world();
    branch(&mut w, "bad", &[("bad.txt", "BROKEN\n")]);
    configure(
        &w,
        &["bad"],
        Extra::list(json!({ "harness": { "command": ["/nonexistent/harness", "{prompt_file}"] } })),
    );
    let result = run(&mut w, &["build"]);
    assert_eq!(result.code, 3, "{}", result.all());
    assert!(
        result
            .err
            .contains("warning: harness /nonexistent/harness is not executable"),
        "{}",
        result.err
    );
}

/// The output, report and prompts are `harness-check-fixed`'s.
#[test]
fn a_harness_build_fix_becomes_its_own_commit_and_the_steps_rerun_the_next_build_drops_it() {
    let mut w = world();
    branch(&mut w, "bad", &[("bad.txt", "BROKEN\n")]);
    let h = stub_harness(
        &w,
        &format!("echo \"$DEBASER_TASK\" > \"$(dirname \"$0\")/kind\"\n{}", fix_broken()),
    );
    configure(&w, &["bad"], harnessed(&h, json!({})));
    let result = run(&mut w, &["build"]);
    assert_eq!(result.code, 0, "{}", result.all());
    assert_eq!(read(h.bin.join("kind")), "check\n");
    assert_eq!(
        message(&w, "HEAD"),
        "debaser: fix typecheck (agent)\n\nFixed-By: harness"
    );
    let sources: Vec<String> = stamped(&w).into_iter().map(|s| s.source).collect();
    assert_eq!(sources, ["bad"]);
    assert!(result.out.contains("agent fix"), "{}", result.out);
    assert_eq!(git(&w, &w.clone, &["status", "--porcelain"]), "");
    // Rebuilding starts from upstream again: the old fix is gone, a new one is made.
    let again = run(&mut w, &["build"]);
    assert_eq!(again.code, 0, "{}", again.all());
    assert_eq!(h.calls(), 2);
    assert_eq!(
        subjects(&w, "upstream/main..HEAD"),
        ["debaser: fix typecheck (agent)", "Merge bad: about bad"]
    );
}

/// The output and report of running out of attempts are
/// `stop-harness-exhausted-continue`'s.
#[test]
fn a_harness_that_changes_nothing_exhausts_its_attempts_upstream_breakage_never_calls_it() {
    let mut w = world();
    branch(&mut w, "bad", &[("bad.txt", "BROKEN\n")]);
    let idle = stub_harness(&w, "true");
    configure(&w, &["bad"], harnessed(&idle, json!({ "attempts": 2 })));
    let result = run(&mut w, &["build"]);
    assert_eq!(result.code, 5, "{}", result.all());
    assert_eq!(idle.calls(), 2);
    assert_eq!(state(&w).expect("a stopped run").step(), Some("typecheck"));

    let mut u = world();
    upstream_moves(&mut u, &[("upstream.txt", "BROKEN\n")]);
    branch_from(&mut u, "fine", &[("fine.txt", "fine\n")], "main");
    let unused = stub_harness(&u, fix_broken());
    configure(&u, &["fine"], harnessed(&unused, json!({})));
    let broken = run(&mut u, &["build"]);
    assert_eq!(broken.code, 4, "{}", broken.all());
    assert_eq!(unused.calls(), 0);
}

/// The output and the report's harness section are `harness-claude-stream`'s.
#[test]
fn a_claude_harness_logs_readable_text_keeps_the_raw_stream_and_records_tokens() {
    let mut w = world();
    conflicting(&mut w);
    let h = stub_harness(&w, &format!("{}\n{}\n{}", keep_args(), take_theirs(), claude_stream()));
    configure(&w, &["left", "right"], harnessed(&h, json!({ "kind": "claude" })));
    let result = run(&mut w, &["build"]);
    assert_eq!(result.code, 0, "{}", result.all());
    let log = read(latest(&w).join("prompts/01-conflict.log"));
    assert!(log.contains("Keeping both import blocks."), "{log}");
    assert!(!log.contains("\"type\":\"assistant\""), "{log}");
    assert!(read(latest(&w).join("prompts/01-conflict.jsonl")).contains("\"type\":\"result\""));
    let argv = h.argv();
    assert_eq!(argv[argv.len() - 3..], ["--output-format", "stream-json", "--verbose"]);
    let doc: Value = serde_json::from_str(&read(latest(&w).join("result.json"))).unwrap();
    assert_eq!(
        doc["result"]["harness"],
        json!({ "calls": 1, "tokens": { "input": 51000, "output": 7400 } })
    );
}

/// 0.1.x's test listened on an in-process sink; the Rust tests run the binary,
/// so the live view on a terminal is the sink: the agent's lines show as the
/// view's activity while the call runs, and the build goes on to its card. A
/// sink that panics on them stops nothing (`live::events` unit tests).
#[test]
fn a_claude_harness_s_activity_reaches_the_live_view() {
    let mut w = world();
    conflicting(&mut w);
    let h = stub_harness(&w, &format!("{}\n{}", take_theirs(), claude_stream()));
    configure(&w, &["left", "right"], harnessed(&h, json!({ "kind": "claude" })));
    let result = run_with(&mut w, With::live(), &["build"]);
    assert_eq!(result.code, 0, "{}", result.all());
    let shown = unpainted(&result.out);
    // The agent's line is the view's activity, under the call it belongs to:
    // the patch, the agent, the files, the attempt and its limit.
    assert!(shown.contains(" ▏ Keeping both import blocks."), "{shown}");
    assert!(
        shown.contains("right   ✦ claude resolving base.txt · try 1/3"),
        "{shown}"
    );
    // The call's token usage reaches the card.
    assert!(shown.contains("✦ tokens  58.4k  right 58.4k"), "{shown}");
    assert!(shown.contains("✓ built"), "{shown}");
    assert!(read(latest(&w).join("prompts/01-conflict.log")).contains("Keeping both import blocks."));
}

/// The output, log list and report are `harness-plain-kind`'s.
#[test]
fn a_harness_without_kind_is_run_and_logged_as_today() {
    let mut w = world();
    conflicting(&mut w);
    let h = stub_harness(&w, &format!("{}\n{}\necho plain words", keep_args(), take_theirs()));
    configure(&w, &["left", "right"], harnessed(&h, json!({})));
    let result = run(&mut w, &["build"]);
    assert_eq!(result.code, 0, "{}", result.all());
    assert!(!h.argv().iter().any(|a| a == "--output-format"), "{:?}", h.argv());
    assert!(!latest(&w).join("prompts/01-conflict.jsonl").exists());
    assert!(read(latest(&w).join("prompts/01-conflict.log")).contains("plain words\n"));
    assert!(result.err.contains("plain words\n"), "{}", result.err);
}

/// The report's harness lines are `stop-harness-exhausted-continue`'s.
#[test]
fn rejected_fixes_are_recorded_as_harness_calls() {
    let mut w = world();
    branch(&mut w, "bad", &[("bad.txt", "BROKEN\n")]);
    let h = stub_harness(&w, "true");
    configure(&w, &["bad"], harnessed(&h, json!({ "attempts": 2 })));
    let result = run(&mut w, &["build"]);
    assert_eq!(result.code, 5, "{}", result.all());
    let uses: Vec<_> = state(&w)
        .expect("a stopped run")
        .harness
        .uses
        .into_iter()
        .map(|u| (u.call, u.kind, u.step, u.attempt, u.ok, u.reason))
        .collect();
    let changed_nothing = |call: u32, attempt: u32| {
        (
            call,
            HarnessTask::Check,
            Some("typecheck".to_string()),
            attempt,
            false,
            Some("it changed nothing".to_string()),
        )
    };
    assert_eq!(uses, [changed_nothing(1, 1), changed_nothing(2, 2)]);
    assert!(
        read(latest(&w).join("report.md")).contains(
            "## Harness\n\n- 2 calls, 0 accepted, tokens unknown\n- typecheck fix try 1: rejected: it changed nothing, tokens unknown\n- typecheck fix try 2: rejected: it changed nothing, tokens unknown\n"
        )
    );
}

#[test]
fn after_a_harness_fix_every_step_runs_again_so_a_fix_cant_break_a_step_that_passed() {
    let mut w = world();
    branch(&mut w, "flaky", &[("flaky.txt", "FAILTEST\n")]);
    // The first fix passes the tests by breaking typecheck; the second fixes typecheck.
    let h = stub_harness(
        &w,
        "if grep -qs FAILTEST flaky.txt; then echo BROKEN > flaky.txt; else echo fine > flaky.txt; fi",
    );
    let steps = with_step("test", &["sh", "-c", "! grep -rqs FAILTEST --include=*.txt ."]);
    configure(&w, &["flaky"], harnessed_with(&h, json!({}), steps));
    let result = run(&mut w, &["build"]);
    assert_eq!(result.code, 0, "{}", result.all());
    assert_eq!(h.calls(), 2);
    assert_eq!(read(w.clone.join("flaky.txt")), "fine\n");
    assert_eq!(
        subjects(&w, "upstream/main..HEAD"),
        [
            "debaser: fix typecheck (agent)",
            "debaser: fix test (agent)",
            "Merge flaky: about flaky"
        ]
    );
}

#[test]
fn a_second_fix_for_the_same_step_is_recorded_against_the_failure_it_answered() {
    let mut w = world();
    branch(&mut w, "bad", &[("bad.txt", "BROKEN-ONE\n")]);
    let h = stub_harness(
        &w,
        "if grep -qs BROKEN-ONE bad.txt; then echo BROKEN-TWO > bad.txt; else echo fine > bad.txt; fi",
    );
    let steps = with_step("typecheck", &["sh", "-c", "! grep -rhs BROKEN --include=*.txt ."]);
    configure(&w, &["bad"], harnessed_with(&h, json!({}), steps));
    let result = run(&mut w, &["build"]);
    assert_eq!(result.code, 0, "{}", result.all());
    assert_eq!(h.calls(), 2);
    let first = read(latest(&w).join("steps/typecheck-failed-1.log"));
    let second = read(latest(&w).join("steps/typecheck-failed-2.log"));
    assert!(first.contains("BROKEN-ONE"), "{first}");
    assert!(second.contains("BROKEN-TWO"), "{second}");
    assert!(!second.contains("BROKEN-ONE"), "{second}");
}

#[test]
fn a_fix_for_every_step_within_one_attempt_each_still_finishes_the_run() {
    let mut w = world();
    branch(
        &mut w,
        "four",
        &[
            ("a.txt", "INSTALLX\n"),
            ("b.txt", "BROKEN\n"),
            ("c.txt", "FAILTEST\n"),
            ("d.txt", "BUILDX\n"),
        ],
    );
    let fails = |name: &str, marker: &str| {
        step(
            name,
            &["sh", "-c", &format!("! grep -rqs {marker} --include=*.txt . && true")],
        )
    };
    // Each call repairs the first marker left, which is the one the failing step checks.
    let h = stub_harness(
        &w,
        "for m in INSTALLX BROKEN FAILTEST BUILDX; do f=$(grep -rls --include=*.txt \"$m\" . | head -1); if [ -n \"$f\" ]; then echo fine > \"$f\"; exit 0; fi; done",
    );
    let recipe = StubRecipe {
        steps: vec![
            fails("install", "INSTALLX"),
            fails("typecheck", "BROKEN"),
            fails("test", "FAILTEST"),
            step(
                "build",
                &[
                    "sh",
                    "-c",
                    "! grep -rqs BUILDX --include=*.txt . && mkdir -p \"$(dirname \"$1\")\" && touch \"$1\"",
                    "build",
                    "{artifact}",
                ],
            ),
        ],
        ..StubRecipe::default()
    };
    configure(&w, &["four"], harnessed_with(&h, json!({ "attempts": 1 }), recipe));
    // Four failures, each run again, tried on upstream, attributed and fixed:
    // about 10 s alone, but past `run`'s 120 s with the other tests in parallel.
    let slow = With {
        timeout: Some(600),
        ..Default::default()
    };
    let result = run_with(&mut w, slow, &["build"]);
    assert!(!result.err.contains("debaser: cannot"), "{}", result.err);
    assert_eq!(result.code, 0, "{}", result.all());
    assert_eq!(h.calls(), 4);
}

#[test]
fn fixes_that_keep_breaking_each_other_stop_at_the_fix_bound_with_exit_5() {
    let mut w = world();
    branch(&mut w, "toggle", &[("toggle.txt", "BROKEN\n")]);
    // Each fix trades one failure for the other.
    let h = stub_harness(
        &w,
        "if grep -qs BROKEN toggle.txt; then echo FAILTEST > toggle.txt; else echo BROKEN > toggle.txt; fi",
    );
    let steps = with_step("test", &["sh", "-c", "! grep -rqs FAILTEST --include=*.txt ."]);
    configure(&w, &["toggle"], harnessed_with(&h, json!({ "attempts": 1 }), steps));
    let result = run(&mut w, &["build"]);
    assert_eq!(result.code, 5, "{}", result.all());
    // One attempt per problem, four steps, no acceptance checks: four fixes at most.
    assert_eq!(h.calls(), 4);
    assert!(result.out.contains("after the harness's 4 fixes"), "{}", result.out);
}

#[test]
fn after_a_fix_the_earlier_steps_run_again_before_the_failing_one_is_judged() {
    let mut w = world();
    branch(&mut w, "src", &[("src.txt", "BROKEN\n")]);
    // native builds from src.txt; test checks what native built.
    let h = stub_harness(&w, "echo fine > src.txt");
    let recipe = only_steps(vec![
        step(
            "native",
            &["sh", "-c", "if [ -f src.txt ]; then cp src.txt native.out; fi"],
        ),
        step("test", &["sh", "-c", "! grep -qs BROKEN native.out"]),
    ]);
    configure(&w, &["src"], harnessed_with(&h, json!({ "attempts": 2 }), recipe));
    let result = run(&mut w, &["build"]);
    assert_eq!(result.code, 0, "{}", result.all());
    assert_eq!(h.calls(), 1);
    assert!(
        result.err.contains("running native again before test"),
        "{}",
        result.err
    );
}

#[test]
fn the_fix_bound_holds_inside_one_problems_attempts_not_only_between_problems() {
    let mut w = world();
    branch(&mut w, "count", &[("patched.txt", "x\n")]);
    // Each fix bumps count.txt: a passes only at 2, b fails only at 2, so after
    // three fixes a fails again with one fix left under the bound of 2 x 2.
    let count = "c=$(cat count.txt 2>/dev/null || echo 0)";
    let h = stub_harness(&w, &format!("{count}; echo $((c+1)) > count.txt"));
    let recipe = only_steps(vec![
        step(
            "a",
            &[
                "sh",
                "-c",
                &format!("test ! -f patched.txt || {{ {count}; [ \"$c\" -eq 2 ]; }}"),
            ],
        ),
        step(
            "b",
            &[
                "sh",
                "-c",
                &format!("test ! -f patched.txt || {{ {count}; [ \"$c\" -ne 2 ]; }}"),
            ],
        ),
    ]);
    configure(&w, &["count"], harnessed_with(&h, json!({ "attempts": 2 }), recipe));
    let result = run(&mut w, &["build"]);
    assert_eq!(result.code, 5, "{}", result.all());
    assert_eq!(h.calls(), 4);
    assert!(
        result.out.contains("a fails again after the harness's 4 fixes"),
        "{}",
        result.out
    );
}

#[test]
fn the_harness_for_each_task_comes_from_its_own_setting_else_the_default() {
    let mut w = world();
    conflicting(&mut w);
    branch(&mut w, "bad", &[("bad.txt", "BROKEN\n")]);
    let conflict_harness = stub_harness(&w, take_theirs());
    let check_harness = stub_harness(&w, fix_broken());
    let fallback = stub_harness(&w, "true");
    let tasks = json!({
        "tasks": {
            "conflict": { "command": conflict_harness.command() },
            "check": { "command": check_harness.command() },
        }
    });
    configure(&w, &["left", "right", "bad"], harnessed(&fallback, tasks));
    let result = run(&mut w, &["build"]);
    assert_eq!(result.code, 0, "{}", result.all());
    assert_eq!(
        [conflict_harness.calls(), check_harness.calls(), fallback.calls()],
        [1, 1, 0]
    );

    let mut v = world();
    branch(&mut v, "bad", &[("bad.txt", "BROKEN\n")]);
    let only = stub_harness(&v, fix_broken());
    let tasks = json!({ "tasks": { "conflict": { "command": ["/nonexistent"] } } });
    configure(&v, &["bad"], harnessed(&only, tasks));
    let result = run(&mut v, &["build"]);
    assert_eq!(result.code, 0, "{}", result.all());
    assert_eq!(only.calls(), 1);
}

#[test]
fn a_harness_retry_keeps_the_files_rerere_replayed_staged_so_a_later_attempt_can_pass() {
    let mut w = world();
    conflicting(&mut w);
    configure(&w, &["left", "right"], Extra::default());
    let stopped = run(&mut w, &["build"]);
    assert_eq!(stopped.code, 2, "{}", stopped.all());
    write(&w.clone, &[("base.txt", "one\nBOTH\nthree\n")]);
    git(&w, &w.clone, &["add", "base.txt"]);
    let resumed = run(&mut w, &["continue"]);
    assert_eq!(resumed.code, 0, "{}", resumed.all());
    // Now right also conflicts in a file rerere knows nothing about.
    for (name, text) in [("left", "{\"left\":1}\n"), ("right", "{\"right\":1}\n")] {
        git(&w, &w.clone, &["checkout", "-q", name]);
        commit(&w, &w.clone, &[("package.json", text)], "change");
    }
    git(&w, &w.clone, &["checkout", "-q", "debaser"]);
    // The first attempt leaves the markers in; the second resolves.
    let h = stub_harness(
        &w,
        &format!(
            "[ \"$(wc -l < \"$(dirname \"$0\")/calls\")\" -ge 2 ] || exit 0\n{}",
            take_theirs()
        ),
    );
    configure(&w, &["left", "right"], harnessed(&h, json!({ "attempts": 2 })));
    let result = run(&mut w, &["build"]);
    assert_eq!(result.code, 0, "{}", result.all());
    assert_eq!(h.calls(), 2);
    assert_eq!(read(w.clone.join("base.txt")), "one\nBOTH\nthree\n");
    assert_eq!(read(w.clone.join("package.json")), "{\"right\":1}\n");
}

#[test]
fn the_conflict_prompt_for_a_pr_carries_its_link_and_description() {
    let mut w = world();
    branch(&mut w, "left", &[("base.txt", "one\nLEFT\nthree\n")]);
    pull_request(&mut w, "acme/widget", 8, &[("base.txt", "one\nPR\nthree\n")]);
    no_gh(&mut w);
    let h = stub_harness(
        &w,
        &format!("cp \"$1\" \"$(dirname \"$0\")/prompt-file\"\n{}", take_theirs()),
    );
    configure(&w, &["left", "#8"], harnessed(&h, json!({})));
    let result = run(&mut w, &["build"]);
    assert_eq!(result.code, 0, "{}", result.all());
    let prompt = read(h.bin.join("prompt-file"));
    assert!(prompt.contains("- Patch: acme/widget#8"), "{prompt}");
    assert!(prompt.contains("- Description: about #8"), "{prompt}");
    assert!(
        prompt.contains("- Pull request: https://github.com/acme/widget/pull/8"),
        "{prompt}"
    );
}

#[test]
fn a_harness_that_times_out_takes_its_children_with_it() {
    let mut w = world();
    conflicting(&mut w);
    // The harness and its background child hold a FIFO open; its reader sees the end only once both are gone.
    let dir = w.root.join("fifo");
    fs::create_dir_all(&dir).unwrap();
    let fifo = dir.join("held");
    let made = Command::new("mkfifo").arg(&fifo).status().unwrap();
    assert!(made.success());
    let mut reader = Command::new("cat").arg(&fifo).stdout(Stdio::null()).spawn().unwrap();
    let h = stub_harness(
        &w,
        &format!("exec 3>\"{}\"\n(exec sleep 30) &\nexec sleep 30", fifo.display()),
    );
    configure(
        &w,
        &["left", "right"],
        harnessed(&h, json!({ "attempts": 1, "timeout": 1 })),
    );
    let result = run(&mut w, &["build"]);
    let deadline = Instant::now() + Duration::from_secs(5);
    let gone = loop {
        if reader.try_wait().unwrap().is_some() {
            break true;
        }
        if Instant::now() >= deadline {
            break false;
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    let _ = reader.kill();
    let _ = reader.wait();
    assert_eq!(result.code, 5, "{}", result.all());
    assert!(gone, "the harness's child still holds the FIFO");
}

/// Spec 015, US4: a duration string sets the timeout in seconds.
#[test]
fn a_duration_string_sets_the_harness_timeout() {
    rejected_until_attempts_run_out(
        &mut world(),
        "exec sleep 30",
        json!({ "timeout": "1s" }),
        "timed out after 1s",
    );
}

/// The timeout stop's documented recovery: the stop names `harness.timeout`,
/// and raising it, then `continue`, makes a new attempt that runs under the
/// new limit (`stop-harness-exhausted-continue` covers that `continue` asks a
/// stopped harness again; this one covers the raised limit).
#[test]
fn continue_after_a_timeout_stop_asks_the_harness_again_under_the_raised_timeout() {
    let mut w = world();
    conflicting(&mut w);
    // While the flag exists the call sleeps past the limit; without it, it
    // sleeps 3s, longer than the stopped run's 1s limit but well inside the
    // raised one, and then resolves the conflict.
    let slow = w.root.join("slow");
    fs::write(&slow, "").unwrap();
    let h = stub_harness(
        &w,
        &format!(
            "if [ -f \"{}\" ]; then exec sleep 60; fi\nsleep 3\n{}",
            slow.display(),
            take_theirs()
        ),
    );
    configure(
        &w,
        &["left", "right"],
        harnessed(&h, json!({ "attempts": 2, "timeout": 1 })),
    );
    let stopped = run(&mut w, &["build"]);
    assert_eq!(stopped.code, 5, "{}", stopped.all());
    assert_eq!(h.calls(), 2);
    assert!(
        stopped.out.contains("harness.timeout in") && stopped.out.contains("raise the time limit"),
        "{}",
        stopped.out
    );
    // The documented recovery: raise the limit, then continue.
    fs::remove_file(&slow).unwrap();
    let raised = run(&mut w, &["config", "set", "harness.timeout", "10m"]);
    assert_eq!(raised.code, 0, "{}", raised.all());
    let resumed = run(&mut w, &["continue"]);
    assert_eq!(resumed.code, 0, "{}", resumed.all());
    // The new attempt ran under the raised limit: its 3s sleep outlives the
    // stopped run's 1s, and the resolution was accepted.
    assert_eq!(h.calls(), 3);
    assert_eq!(read(w.clone.join("base.txt")), "one\nRIGHT\nthree\n");
    assert_eq!(
        message(&w, "HEAD^{/Merge right}"),
        "Merge right: about right\n\nResolved-By: harness"
    );
    assert!(state(&w).is_none());
}

/// Spec 015, US2: a profile kind with no command runs its built-in call.
#[test]
fn a_profile_kind_runs_its_builtin_call_without_a_command() {
    let mut w = world();
    conflicting(&mut w);
    let log = w.root.join("claude-argv");
    let stub = stub_harness(
        &w,
        &format!("printf '%s\\n' \"$@\" > \"{}\"\n{}", log.display(), take_theirs()),
    );
    // The profile's executable is the one `which_in` finds on PATH.
    let bin = w.root.join("bin");
    fs::create_dir_all(&bin).unwrap();
    let claude = bin.join("claude");
    fs::copy(&stub.path, &claude).unwrap();
    fs::set_permissions(&claude, fs::Permissions::from_mode(0o755)).unwrap();
    configure(
        &w,
        &["left", "right"],
        Extra::list(json!({ "harness": { "kind": "claude", "attempts": 1 } })),
    );
    let result = run(&mut w, &["build"]);
    assert_eq!(result.code, 0, "{}", result.all());
    let argv: Vec<String> = read(&log).lines().map(str::to_string).collect();
    // The documented call: claude -p "Follow the instructions in {prompt_file}"
    // --allowedTools Read,Edit,Write,Grep,Glob --setting-sources user
    // --strict-mcp-config, with the prompt file resolved and the streaming
    // flags debaser appends. The settings pin keeps a .claude/settings.json
    // in the build tree from widening the call's grants, and the MCP pin
    // keeps a .mcp.json there from starting servers (the tree holds merged
    // third-party patches).
    assert_eq!(argv.first().map(String::as_str), Some("-p"), "{argv:?}");
    assert!(
        argv.get(1)
            .is_some_and(|a| a.starts_with("Follow the instructions in ") && a.contains("conflict")),
        "{argv:?}"
    );
    assert!(argv.iter().any(|a| a == "--allowedTools"), "{argv:?}");
    assert!(argv.iter().any(|a| a == "Read,Edit,Write,Grep,Glob"), "{argv:?}");
    assert!(argv.iter().any(|a| a == "--setting-sources"), "{argv:?}");
    assert!(argv.iter().any(|a| a == "user"), "{argv:?}");
    assert!(argv.iter().any(|a| a == "--strict-mcp-config"), "{argv:?}");
    assert!(argv.iter().any(|a| a == "--output-format"), "{argv:?}");
}

/// The built-in opencode call disables the build tree's project config: a
/// merged third-party patch's `opencode.json` (commands, MCP servers) must not
/// reach the agent, while the inherited environment still applies.
#[test]
fn the_builtin_opencode_call_runs_with_project_config_disabled() {
    let mut w = world();
    conflicting(&mut w);
    let log = w.root.join("opencode-env");
    // The stub resolves the conflict and dumps its environment.
    let stub = stub_harness(&w, &format!("env > \"{}\"\n{}", log.display(), take_theirs()));
    let bin = w.root.join("bin");
    fs::create_dir_all(&bin).unwrap();
    let opencode = bin.join("opencode");
    fs::copy(&stub.path, &opencode).unwrap();
    fs::set_permissions(&opencode, fs::Permissions::from_mode(0o755)).unwrap();
    configure(
        &w,
        &["left", "right"],
        Extra::list(json!({ "harness": { "kind": "opencode", "attempts": 1 } })),
    );
    let result = run(&mut w, &["build"]);
    assert_eq!(result.code, 0, "{}", result.all());
    let env = read(&log);
    assert!(env.lines().any(|l| l == "OPENCODE_CONFIG_PROJECT_DISABLE=1"), "{env}");
}

/// That a bun build's leftover is a leftover is
/// `run::leftover::tests::an_interrupted_bun_build_and_the_recipes_globs_are_leftovers`.
#[test]
fn a_fix_never_commits_the_temporary_files_a_build_leaves() {
    let mut w = world();
    branch(&mut w, "bad", &[("bad.txt", "BROKEN\n")]);
    let h = stub_harness(
        &w,
        &format!("{}\necho junk > .0123abcd-00000000.bun-build", fix_broken()),
    );
    configure(&w, &["bad"], harnessed(&h, json!({})));
    let result = run(&mut w, &["build"]);
    assert_eq!(result.code, 0, "{}", result.all());
    assert_eq!(
        git(&w, &w.clone, &["show", "--name-only", "--format=", "HEAD"]),
        "bad.txt"
    );
}

#[test]
fn continue_after_an_interrupted_harness_conflict_call_commits_leftovers_that_pass_the_checks_as_the_agents() {
    let mut w = world();
    conflicting(&mut w);
    configure(&w, &["left", "right"], Extra::default());
    let stopped = run(&mut w, &["build"]);
    assert_eq!(stopped.code, 2, "{}", stopped.all());
    interrupt_conflict(&w, "right", &["base.txt"]);
    git(&w, &w.clone, &["checkout", "-q", "--theirs", "--", "base.txt"]);
    let resumed = run(&mut w, &["continue"]);
    assert_eq!(resumed.code, 0, "{}", resumed.all());
    assert_eq!(
        message(&w, "HEAD^{/Merge right}"),
        "Merge right: about right\n\nResolved-By: harness"
    );
    assert!(
        resumed.out.contains("agent resolved the conflict in right"),
        "{}",
        resumed.out
    );
    let report = read(latest(&w).join("report.md"));
    assert!(
        report.contains("## Agent-resolved merges\n\n- right: base.txt\n"),
        "{report}"
    );
    assert!(state(&w).is_none());
}

#[test]
fn continue_after_an_interrupted_harness_conflict_call_rejects_leftovers_that_fail_the_checks() {
    let mut w = world();
    conflicting(&mut w);
    configure(&w, &["left", "right"], Extra::default());
    let stopped = run(&mut w, &["build"]);
    assert_eq!(stopped.code, 2, "{}", stopped.all());
    let before = head(&w);
    interrupt_conflict(&w, "right", &["base.txt"]);
    git(&w, &w.clone, &["checkout", "-q", "--theirs", "--", "base.txt"]);
    write(&w.clone, &[("package.json", "changed\n")]);
    let resumed = run(&mut w, &["continue"]);
    assert_eq!(resumed.code, 2, "{}", resumed.all());
    assert!(
        resumed
            .out
            .contains("the interrupted harness resolution of right was rejected"),
        "{}",
        resumed.out
    );
    assert!(
        resumed.out.contains("outside the conflict: package.json"),
        "{}",
        resumed.out
    );
    assert_eq!(head(&w), before);
    let merging = tip(&w, "MERGE_HEAD").unwrap_or_default();
    assert!(Regex::new("^[0-9a-f]{40}$").unwrap().is_match(&merging), "{merging}");
    let report = read(latest(&w).join("report.md"));
    assert!(report.contains("Result: stopped (exit 2)"), "{report}");
    assert!(state(&w).expect("a stopped run").harness.current.is_none());
}

#[test]
fn continue_after_an_interrupted_harness_build_call_commits_an_accepted_fix_as_the_agents_and_hands_it_off() {
    let mut w = world();
    branch(&mut w, "bad", &[("bad.txt", "BROKEN\n")]);
    configure(&w, &["bad"], Extra::default());
    let stopped = run(&mut w, &["build"]);
    assert_eq!(stopped.code, 3, "{}", stopped.all());
    interrupt_check(&w, "typecheck", &step_log(&w, "typecheck"));
    write(&w.clone, &[("bad.txt", "fixed\n")]);
    let resumed = run(&mut w, &["continue"]);
    assert_eq!(resumed.code, 0, "{}", resumed.all());
    assert_eq!(
        message(&w, "HEAD"),
        "debaser: fix typecheck (agent)\n\nFixed-By: harness"
    );
    assert!(
        Regex::new("agent fix [0-9a-f]{7} for typecheck")
            .unwrap()
            .is_match(&resumed.out),
        "{}",
        resumed.out
    );
    let report = read(latest(&w).join("report.md"));
    assert!(
        Regex::new(r"## Fix commits\n\n- [0-9a-f]{7} typecheck \(agent\): bad\.txt\n")
            .unwrap()
            .is_match(&report),
        "{report}"
    );
    assert_eq!(handoffs(&w), ["bad.md"]);
    assert!(read(latest(&w).join("handoffs/bad.md")).contains("- Kind: build-drift\n"));
}

#[test]
fn continue_after_an_interrupted_harness_build_call_that_changed_nothing_stops_without_committing() {
    let mut w = world();
    branch(&mut w, "bad", &[("bad.txt", "BROKEN\n")]);
    configure(&w, &["bad"], Extra::default());
    let stopped = run(&mut w, &["build"]);
    assert_eq!(stopped.code, 3, "{}", stopped.all());
    let before = head(&w);
    interrupt_check(&w, "typecheck", &step_log(&w, "typecheck"));
    let resumed = run(&mut w, &["continue"]);
    assert_eq!(resumed.code, 3, "{}", resumed.all());
    assert!(
        resumed
            .out
            .contains("the interrupted harness fix for typecheck was rejected\n  it changed nothing\n"),
        "{}",
        resumed.out
    );
    assert_eq!(head(&w), before);
    let s = state(&w).expect("a stopped run");
    assert_eq!(s.phase.name(), "verify");
    assert!(s.harness.current.is_none());
}

#[test]
fn continue_after_a_conflict_harness_that_failed_to_run_asks_it_again() {
    let mut w = world();
    conflicting(&mut w);
    let dir = w.root.join("auth");
    fs::create_dir_all(&dir).unwrap();
    let flag = dir.join("expired");
    fs::write(&flag, "").unwrap();
    let h = stub_harness(
        &w,
        &format!(
            "if [ -f \"{}\" ]; then echo \"session expired\" >&2; exit 1; fi\n{}",
            flag.display(),
            take_theirs()
        ),
    );
    configure(&w, &["left", "right"], harnessed(&h, json!({ "attempts": 3 })));
    let stopped = run(&mut w, &["build"]);
    assert_eq!(stopped.code, 5, "{}", stopped.all());
    assert!(
        stopped.out.contains(
            "the harness could not resolve the conflict in right\n  the harness exited 1. It said: session expired\n"
        ),
        "{}",
        stopped.out
    );
    assert_eq!(h.calls(), 1);
    fs::remove_file(&flag).unwrap();
    let resumed = run(&mut w, &["continue"]);
    assert_eq!(resumed.code, 0, "{}", resumed.all());
    assert_eq!(h.calls(), 2);
    assert_eq!(
        message(&w, "HEAD^{/Merge right}"),
        "Merge right: about right\n\nResolved-By: harness"
    );
}

#[test]
fn a_recipes_leftovers_are_never_committed_with_a_fix() {
    let mut w = world();
    branch(&mut w, "bad", &[("bad.txt", "BROKEN\n")]);
    let h = stub_harness(
        &w,
        &format!("{}\nmkdir -p cache && echo junk > cache/tmp.o", fix_broken()),
    );
    configure(
        &w,
        &["bad"],
        Extra {
            raw: "temporary_files = [\"cache/**\"]\n".into(),
            ..harnessed(&h, json!({}))
        },
    );
    let result = run(&mut w, &["build"]);
    assert_eq!(result.code, 0, "{}", result.all());
    assert_eq!(
        git(&w, &w.clone, &["show", "--name-only", "--format=", "HEAD"]),
        "bad.txt"
    );
}
