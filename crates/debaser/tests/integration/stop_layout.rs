//! Spec 007: stops that say what is wrong with the harness and how to fix it,
//! with copyable commands and an aligned details block. Each harness case
//! uses a stub harness that fails the way a real one does, follows the
//! printed fix, and checks that `debaser continue` goes on (SC-003).

use std::fs;
use std::os::unix::fs::PermissionsExt;

use serde_json::{Value, json};

use crate::common::*;

/// The patch list's `harness` with `h`'s command and `more` keys.
fn harnessed(h: &Harness, more: Value) -> Extra {
    Extra::list(json!({ "harness": h.config(more) }))
}

/// Replaces what the stub harness does: the user fixed the harness.
fn repair(h: &Harness, body: &str) {
    fs::write(&h.path, format!("#!/bin/sh\n{body}\n")).unwrap();
    fs::set_permissions(&h.path, fs::Permissions::from_mode(0o755)).unwrap();
}

/// The stop's lines from its headline on.
fn stop_lines(out: &str) -> Vec<&str> {
    let lines: Vec<&str> = out.lines().collect();
    let at = lines
        .iter()
        .position(|l| l.starts_with("debaser stopped: "))
        .unwrap_or_else(|| panic!("no stop in {out}"));
    lines[at..].to_vec()
}

/// The commands of the `To fix it:` block.
fn fix_block<'a>(lines: &[&'a str]) -> Vec<&'a str> {
    let at = lines.iter().position(|l| *l == "  To fix it:").expect("a fix block");
    lines[at + 1..]
        .iter()
        .take_while(|l| l.starts_with("    "))
        .copied()
        .collect()
}

/// Every detail value starts in one display column.
fn assert_aligned(lines: &[&str]) {
    let labels = [
        "Conflicts",
        "Step",
        "Checks",
        "Build dir",
        "Report",
        "Handoffs",
        "Harness log",
    ];
    let columns: Vec<usize> = lines
        .iter()
        .filter_map(|l| {
            let rest = l.strip_prefix("  ")?;
            let label = labels.iter().find(|lb| rest.starts_with(**lb))?;
            let gap = rest[label.len()..].len() - rest[label.len()..].trim_start().len();
            Some(2 + label.chars().count() + gap)
        })
        .collect();
    assert!(columns.len() >= 3, "{lines:#?}");
    assert!(columns.iter().all(|c| *c == columns[0]), "{columns:?} in {lines:#?}");
}

fn conflict_world(body: &str, more: Value) -> (World, Harness) {
    let mut w = world();
    conflicting(&mut w);
    let h = stub_harness(&w, body);
    configure(&w, &["left", "right"], harnessed(&h, more));
    (w, h)
}

#[test]
fn a_harness_that_is_not_logged_in_names_the_login_fix_once() {
    let (mut w, h) = conflict_world(
        "echo 'Not logged in · Please run /login' >&2; exit 1",
        json!({ "kind": "claude" }),
    );
    let result = run(&mut w, &["build"]);
    assert_eq!(result.code, 5, "{}", result.all());
    let lines = stop_lines(&result.out);
    let cmd = h.path.display().to_string();
    assert_eq!(
        lines[..2],
        [
            "debaser stopped: the harness could not resolve the conflict in right",
            &format!("  {cmd} is not logged in. It said: Not logged in · Please run /login"),
        ]
    );
    assert_eq!(result.out.matches("Please run /login").count(), 1, "{}", result.out);
    let fix = fix_block(&lines);
    assert!(fix[0].starts_with(&format!("    {cmd} auth status  ")), "{fix:?}");
    assert!(fix[1].starts_with(&format!("    {cmd}  ")), "{fix:?}");
    assert!(fix[1].ends_with("then /login, if it is not logged in"));
    assert!(fix[2].starts_with("    debaser continue  "));
    assert!(lines.contains(&"  Or resolve the conflicts yourself in the build directory, git add the files, then:"));
    assert!(lines.contains(&"  Undo the run: debaser rollback"));
    assert_aligned(&lines);
    // Following the fix: the harness works again, and continue asks it again.
    repair(&h, take_theirs());
    let resumed = run(&mut w, &["continue"]);
    assert_eq!(resumed.code, 0, "{}", resumed.all());
    assert_eq!(read(w.clone.join("base.txt")), "one\nRIGHT\nthree\n");
}

#[test]
fn a_harness_missing_a_command_at_a_failing_step_says_so() {
    let mut w = world();
    branch(&mut w, "bad", &[("bad.txt", "BROKEN\n")]);
    let h = stub_harness(&w, "echo 'sh: node: command not found' >&2; exit 127");
    configure(&w, &["bad"], harnessed(&h, json!({})));
    let result = run(&mut w, &["build"]);
    assert_eq!(result.code, 5, "{}", result.all());
    let lines = stop_lines(&result.out);
    let cmd = h.path.display().to_string();
    assert_eq!(
        lines[..2],
        [
            "debaser stopped: the harness could not fix typecheck",
            &format!("  {cmd} could not find a command it needs. It said: sh: node: command not found"),
        ]
    );
    // The fix is the harness by hand, on the prompt for fixing the step.
    let fix = fix_block(&lines);
    assert!(
        fix[0].contains("&& ( export DEBASER_TASK=check DEBASER_PROMPT="),
        "{fix:?}"
    );
    assert!(fix[0].contains(&format!(" {cmd} ")), "{fix:?}");
    assert!(fix[0].contains("/fix-typecheck.md"), "{fix:?}");
    assert!(fix[0].ends_with("run it by hand to see what is missing"));
    assert_eq!(
        fix[1].split_whitespace().take(2).collect::<Vec<_>>(),
        ["debaser", "continue"]
    );
    assert!(lines.contains(&"  Or fix it yourself in the build directory, then:"));
    assert_eq!(result.out.matches("command not found").count(), 1, "{}", result.out);
    assert_aligned(&lines);
    repair(&h, fix_broken());
    let resumed = run(&mut w, &["continue"]);
    assert_eq!(resumed.code, 0, "{}", resumed.all());
}

#[test]
fn a_harness_that_times_out_every_time_points_at_the_time_limit() {
    let (mut w, h) = conflict_world("exec sleep 5", json!({ "attempts": 2, "timeout": 1 }));
    let result = run(&mut w, &["build"]);
    assert_eq!(result.code, 5, "{}", result.all());
    let lines = stop_lines(&result.out);
    assert_eq!(
        lines[..2],
        [
            "debaser stopped: the harness could not resolve the conflict in right in 2 attempts",
            "  the harness timed out after 1s in every attempt",
        ]
    );
    let fix = fix_block(&lines);
    let list = dir_of(&w).join("patches.json").display().to_string();
    assert!(
        fix[0].starts_with(&format!("    harness.timeout in {list}  ")),
        "{fix:?}"
    );
    assert!(fix[0].ends_with("raise the time limit"));
    assert!(fix[1].starts_with("    debaser continue"));
    repair(&h, take_theirs());
    let resumed = run(&mut w, &["continue"]);
    assert_eq!(resumed.code, 0, "{}", resumed.all());
}

#[test]
fn an_unrecognized_failure_shows_the_harness_command_to_run_by_hand() {
    let (mut w, h) = conflict_world("echo 'segfault at 0x0' >&2; exit 2", json!({}));
    let result = run(&mut w, &["build"]);
    assert_eq!(result.code, 5, "{}", result.all());
    let lines = stop_lines(&result.out);
    assert_eq!(lines[1], "  the harness exited 2. It said: segfault at 0x0");
    let fix = fix_block(&lines);
    let cmd = h.path.display().to_string();
    assert!(
        fix[0].starts_with(&format!(
            "    cd {} && ( export DEBASER_TASK=conflict DEBASER_PROMPT=",
            w.clone.display()
        )),
        "{fix:?}"
    );
    assert!(fix[0].contains(&format!(" {cmd} ")), "{fix:?}");
    assert!(fix[0].contains("/fix-conflict.md"), "{fix:?}");
    assert!(fix[0].ends_with("run it by hand to see the whole output"));
    // The harness log names the call; the prompt the command runs exists.
    let log = lines
        .iter()
        .find(|l| l.starts_with("  Harness log  "))
        .expect("a harness log");
    assert!(log.ends_with("/prompts/01-conflict.log"), "{log}");
    repair(&h, take_theirs());
    let resumed = run(&mut w, &["continue"]);
    assert_eq!(resumed.code, 0, "{}", resumed.all());
}

#[test]
fn a_harness_that_prints_nothing_says_so() {
    let (mut w, _h) = conflict_world("exit 3", json!({}));
    let result = run(&mut w, &["build"]);
    assert_eq!(result.code, 5, "{}", result.all());
    assert_eq!(stop_lines(&result.out)[1], "  the harness exited 3 and printed nothing");
}

/// The JSON output keeps its shape with `--json` (FR-012); the stop goes to
/// standard error in its new layout.
#[test]
fn json_output_keeps_its_shape_when_a_run_stops() {
    let cases: [(&str, Option<&str>, i32); 3] = [
        ("conflict", None, 2),
        ("step", None, 3),
        ("harness", Some("echo 'Invalid API key' >&2; exit 1"), 5),
    ];
    for (case, body, code) in cases {
        let mut w = world();
        let patches: &[&str] = if case == "step" {
            branch(&mut w, "bad", &[("bad.txt", "BROKEN\n")]);
            &["bad"]
        } else {
            conflicting(&mut w);
            &["left", "right"]
        };
        let extra = match body {
            Some(body) => harnessed(&stub_harness(&w, body), json!({})),
            None => Extra::default(),
        };
        configure(&w, patches, extra);
        let result = run(&mut w, &["build", "--json"]);
        assert_eq!(result.code, code, "{case}: {}", result.all());
        let out: Value = serde_json::from_str(&result.out).unwrap_or_else(|e| panic!("{case}: {e}\n{}", result.out));
        assert_eq!(out["outcome"], "stopped", "{case}");
        assert_eq!(out["exitCode"], code, "{case}");
        for key in ["version", "command", "tree", "upstream", "patches"] {
            assert!(out.get(key).is_some(), "{case}: no {key} in {out}");
        }
        assert!(!result.out.contains("debaser stopped"), "{case}");
        let lines = stop_lines(&result.err);
        assert!(
            lines.contains(&"  Undo the run: debaser rollback"),
            "{case}: {lines:#?}"
        );
        assert_aligned(&lines);
    }
}

#[test]
fn wide_characters_in_a_patch_name_keep_the_details_aligned() {
    let mut w = world();
    branch(&mut w, "左", &[("base.txt", "one\nLEFT\nthree\n")]);
    branch(&mut w, "右", &[("base.txt", "one\nRIGHT\nthree\n")]);
    configure(&w, &["左", "右"], Extra::default());
    let result = run(&mut w, &["build"]);
    assert_eq!(result.code, 2, "{}", result.all());
    let lines = stop_lines(&result.out);
    assert_eq!(lines[0], "debaser stopped: merge conflict in 右");
    assert!(lines.contains(&"  Conflicts    右: base.txt"), "{lines:#?}");
    assert_aligned(&lines);
}
