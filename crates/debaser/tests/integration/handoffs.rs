//! Port of `tests/integration/handoffs.test.ts` (see main.rs).

use regex_lite::Regex;
use serde_json::json;

use crate::common::*;

const RULE: &str = "never into the integration branch";

/// The patch list keys for a stub harness running `body`.
fn harness(w: &World, body: &str) -> Extra {
    Extra::list(json!({ "harness": stub_harness(w, body).config(json!({})) }))
}

/// `harness` with the stub recipe's typecheck running `script` instead.
fn harness_with_typecheck(w: &World, body: &str, script: &str) -> Extra {
    Extra {
        recipe: Some(with_step("typecheck", &["sh", "-c", script])),
        ..harness(w, body)
    }
}

fn report(w: &World) -> String {
    read(latest(w).join("report.md"))
}

fn handoff(w: &World, name: &str) -> String {
    read(latest(w).join("handoffs").join(name))
}

#[test]
fn patches_that_only_clash_with_each_other_get_a_note_and_no_handoff_however_resolved() {
    let mut by_harness = world();
    conflicting(&mut by_harness);
    let extra = harness(&by_harness, take_theirs());
    configure(&by_harness, &["left", "right"], extra);
    let built = run(&mut by_harness, &["build"]);
    assert_eq!(built.code, 0, "{}", built.all());
    let text = report(&by_harness);
    assert!(
        text.contains(
            "## Clashes between patches\n\n- right conflicted with left in base.txt (resolved by harness); it merges cleanly onto upstream alone\n"
        ),
        "{text}"
    );
    assert!(handoffs(&by_harness).is_empty());

    let mut by_user = world();
    conflicting(&mut by_user);
    configure(&by_user, &["left", "right"], Extra::default());
    assert_eq!(run(&mut by_user, &["build"]).code, 2);
    let text = report(&by_user);
    assert!(text.contains("(resolved by nobody yet)"), "{text}");
    write(&by_user.clone, &[("base.txt", "one\nBOTH\nthree\n")]);
    git(&by_user, &by_user.clone, &["add", "base.txt"]);
    let resumed = run(&mut by_user, &["continue"]);
    assert_eq!(resumed.code, 0, "{}", resumed.all());
    let text = report(&by_user);
    assert!(text.contains("in base.txt (resolved by user)"), "{text}");
    assert!(handoffs(&by_user).is_empty());
}

#[test]
fn an_agent_fix_for_a_patch_that_fails_alone_on_upstream_hands_off_build_drift_to_that_patch() {
    let mut w = world();
    branch(&mut w, "fine", &[("fine.txt", "fine\n")]);
    branch(&mut w, "bad", &[("bad.txt", "BROKEN\n")]);
    let extra = harness(&w, fix_broken());
    configure(&w, &["fine", "bad"], extra);
    let result = run(&mut w, &["build"]);
    assert_eq!(result.code, 0, "{}", result.all());
    assert_eq!(handoffs(&w), ["bad.md"]);
    let text = handoff(&w, "bad.md");
    for part in [
        "- Kind: build-drift\n",
        "debaser: fix typecheck (agent)",
        "bad.txt",
        RULE,
    ] {
        assert!(text.contains(part), "{part}:\n{text}");
    }
    let text = report(&w);
    assert!(
        Regex::new(r"## Fix commits\n\n- [0-9a-f]{7} typecheck \(agent\): bad\.txt\n")
            .unwrap()
            .is_match(&text),
        "{text}"
    );
    assert!(text.contains("- typecheck: passed after a fix"), "{text}");
    assert!(text.contains("- build: passed"), "{text}");
}

#[test]
fn an_agent_fix_touching_a_single_patch_that_passes_alone_names_the_other_merged_patches_as_its_clash() {
    let mut w = world();
    branch(&mut w, "a", &[("a.txt", "a\n")]);
    branch(&mut w, "b", &[("b.txt", "b\n")]);
    // Fails with both merged; the output names only a.txt, so only a is implicated.
    let extra = harness_with_typecheck(
        &w,
        "echo ok > ok.txt",
        "test -f ok.txt || test \"$(ls [ab].txt 2>/dev/null | wc -l)\" -lt 2 || { echo \"a.txt broke\"; false; }",
    );
    configure(&w, &["a", "b"], extra);
    let result = run(&mut w, &["build"]);
    assert_eq!(result.code, 0, "{}", result.all());
    assert_eq!(handoffs(&w), ["a.md"]);
    let text = handoff(&w, "a.md");
    assert!(text.contains("clashes with: b"), "{text}");
}

#[test]
fn an_agent_fix_that_no_patch_is_named_for_runs_nothing_to_attribute_it_and_hands_off_nothing() {
    let mut w = world();
    branch(&mut w, "a", &[("a.txt", "a\n")]);
    branch(&mut w, "b", &[("b.txt", "b\n")]);
    // A test runner's file list names every patch's file; the failure names none.
    let extra = harness_with_typecheck(
        &w,
        "echo ok > ok.txt",
        "printf \"a.txt:\\nb.txt:\\n\"; test -f ok.txt || ! test -f a.txt",
    );
    configure(&w, &["a", "b"], extra);
    let result = run(&mut w, &["build"]);
    assert_eq!(result.code, 0, "{}", result.all());
    assert!(
        result
            .err
            .contains("the typecheck fix changed or the failure names; not attributed"),
        "{}",
        result.err
    );
    assert!(!result.err.contains("alone on upstream ("), "{}", result.err);
    assert!(handoffs(&w).is_empty());
    let text = report(&w);
    assert!(
        Regex::new(r"typecheck \(agent\): ok\.txt \(no merged patch .*; no handoff\)")
            .unwrap()
            .is_match(&text),
        "{text}"
    );
}

#[test]
fn a_stop_whose_failure_names_no_file_says_so_without_mentioning_a_fix() {
    let mut w = world();
    branch(&mut w, "a", &[("a.txt", "BROKEN\n")]);
    // The default typecheck stub fails silently (grep -q), so the log names no file.
    configure(&w, &["a"], Extra::default());
    let result = run(&mut w, &["build"]);
    assert_eq!(result.code, 3, "{}", result.all());
    assert!(
        result
            .err
            .contains("no merged patch touches a file the typecheck failure names; not attributed"),
        "{}",
        result.err
    );
    assert!(!result.err.contains("fix changed"), "{}", result.err);
}

#[test]
fn attribution_says_which_patch_it_runs_alone_and_how_many_are_left() {
    let mut w = world();
    branch(&mut w, "fine", &[("fine.txt", "fine\n")]);
    branch(&mut w, "bad", &[("bad.txt", "BROKEN\n")]);
    let extra = harness(&w, fix_broken());
    configure(&w, &["fine", "bad"], extra);
    let result = run(&mut w, &["build"]);
    assert_eq!(result.code, 0, "{}", result.all());
    assert!(
        result
            .err
            .contains("running typecheck with bad alone on upstream (1 of 1, 0 left)"),
        "{}",
        result.err
    );
}

#[test]
fn a_patch_gets_one_handoff_per_run_holding_every_problem_it_has() {
    let mut w = world();
    branch(
        &mut w,
        "stale",
        &[("base.txt", "one\nSTALE\nthree\n"), ("stale.txt", "BROKEN\n")],
    );
    upstream_moves(&mut w, &[("base.txt", "one\nUPSTREAM\nthree\n")]);
    let body = format!(
        "if [ \"$DEBASER_TASK\" = conflict ]; then\n{}\nelse\n{}\nfi",
        take_theirs(),
        fix_broken()
    );
    let extra = harness(&w, &body);
    configure(&w, &["stale"], extra);
    let result = run(&mut w, &["build"]);
    assert_eq!(result.code, 0, "{}", result.all());
    assert_eq!(handoffs(&w), ["stale.md"]);
    let text = handoff(&w, "stale.md");
    for part in ["- Kind: rebase, build-clash\n", "1. (rebase)", "2. (build-clash)"] {
        assert!(text.contains(part), "{part}:\n{text}");
    }
}
