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
fn an_agent_fix_for_two_patches_that_fail_only_together_hands_each_a_clash_with_the_other() {
    let mut w = world();
    branch(&mut w, "a", &[("a.txt", "a\n")]);
    branch(&mut w, "b", &[("b.txt", "b\n")]);
    // Fails with both merged, and names only a.txt: b is found by its merge.
    let extra = harness_with_typecheck(
        &w,
        "echo ok > ok.txt",
        "test -f ok.txt || test \"$(ls [ab].txt 2>/dev/null | wc -l)\" -lt 2 || { echo \"a.txt broke\"; false; }",
    );
    configure(&w, &["a", "b"], extra);
    let result = run(&mut w, &["build"]);
    assert_eq!(result.code, 0, "{}", result.all());
    assert_eq!(handoffs(&w), ["a.md", "b.md"]);
    let text = handoff(&w, "a.md");
    assert!(text.contains("clashes with: b"), "{text}");
    let text = handoff(&w, "b.md");
    assert!(text.contains("clashes with: a"), "{text}");
}

#[test]
fn an_agent_fix_whose_failure_names_no_patch_is_attributed_by_the_merge_it_came_in_with() {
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
    assert_eq!(handoffs(&w), ["a.md"]);
    let text = handoff(&w, "a.md");
    assert!(text.contains("- Kind: build-drift\n"), "{text}");
}

#[test]
fn an_agent_fix_for_a_failure_that_does_not_reproduce_hands_off_nothing_and_says_so() {
    let mut w = world();
    branch(&mut w, "a", &[("a.txt", "a\n")]);
    // Fails in the checkout only: never in the throwaway worktrees.
    let extra = harness_with_typecheck(
        &w,
        "echo ok > ok.txt",
        "case $PWD in */isolated-*) exit 0;; esac; test -f ok.txt || { echo \"a.txt broke\"; false; }",
    );
    configure(&w, &["a"], extra);
    let result = run(&mut w, &["build"]);
    assert_eq!(result.code, 0, "{}", result.all());
    assert_eq!(
        attribution_lines(&result.err),
        [
            "working out which patches the typecheck fix answered",
            "running typecheck on the tree before the fix",
            "the typecheck failure did not reproduce; not attributed",
        ]
    );
    assert!(handoffs(&w).is_empty());
    let text = report(&w);
    assert!(
        text.contains("typecheck (agent): ok.txt (the failure did not reproduce; no handoff)\n"),
        "{text}"
    );
}

#[test]
fn a_stop_whose_failure_names_no_file_is_attributed_without_mentioning_a_fix() {
    let mut w = world();
    branch(&mut w, "a", &[("a.txt", "BROKEN\n")]);
    // The default typecheck stub fails silently (grep -q), so the log names no file.
    configure(&w, &["a"], Extra::default());
    let result = run(&mut w, &["build"]);
    assert_eq!(result.code, 3, "{}", result.all());
    assert_eq!(
        attribution_lines(&result.err),
        [
            "working out which patches typecheck fails on",
            "running typecheck on the stopped tree",
            "running typecheck at the merge of a (run 1 of at most 1)",
            "running typecheck with a alone on upstream",
        ]
    );
    assert!(
        result.all().contains("  Caused by    a fails alone on upstream\n"),
        "{}",
        result.all()
    );
    assert_eq!(handoffs(&w), ["a.md"]);
}

/// debaser's own lines from the start of the attribution to the end of the
/// command, without the prefix.
fn attribution_lines(err: &str) -> Vec<&str> {
    err.lines()
        .filter_map(|l| l.strip_prefix("debaser: "))
        .skip_while(|l| !l.starts_with("working out which patches"))
        .collect()
}

#[test]
fn attribution_of_a_step_that_takes_no_tests_says_which_merge_it_tries() {
    let mut w = world();
    branch(&mut w, "fine", &[("fine.txt", "fine\n")]);
    branch(&mut w, "bad", &[("bad.txt", "BROKEN\n")]);
    let extra = harness(&w, fix_broken());
    configure(&w, &["fine", "bad"], extra);
    let result = run(&mut w, &["build"]);
    assert_eq!(result.code, 0, "{}", result.all());
    assert_eq!(
        attribution_lines(&result.err),
        [
            "working out which patches the typecheck fix answered",
            "running typecheck on the tree before the fix",
            "running typecheck at the merge of bad (run 1 of at most 2)",
            "running typecheck at the merge of fine (run 2 of at most 2)",
            "running typecheck with bad alone on upstream",
        ]
    );
}

/// Prints what `bun test` prints for test files of `<name>|<shell condition>` lines.
const BUN: &str = r#"[ $# -gt 0 ] || set -- *.test.ts
code=0
for file in "$@"; do
  printf '%s:\n' "$file"
  while IFS='|' read -r name condition; do
    [ -n "$condition" ] || continue
    if eval "$condition"; then echo "(pass) $name"; else echo "(fail) $name"; code=1; fi
  done < "$file"
done
exit $code
"#;

/// Four patches that touch the file of a test that fails with a.txt and b.txt
/// together, and another test file that always passes.
fn narrowed_clash(w: &mut World, harness: Option<&str>) {
    let spots = ["one", "two", "three", "four"];
    let text = |changed: Option<&str>| {
        let mut text = "a and b|[ -e ok.txt ] || ! { [ -e a.txt ] && [ -e b.txt ]; }\n".to_string();
        for spot in spots {
            let mark = if changed == Some(spot) { " changed" } else { "" };
            text.push_str(&format!("-\n-\n-\n-\n{spot}{mark}\n"));
        }
        text
    };
    upstream_moves(w, &[("x.test.ts", &text(None)), ("y.test.ts", "fine|true\n")]);
    git(w, &w.clone, &["fetch", "-q", "upstream"]);
    for (name, spot) in ["c", "a", "d", "b"].into_iter().zip(spots) {
        let own = format!("{name}.txt");
        branch(w, name, &[(&own, "x\n"), ("x.test.ts", &text(Some(spot)))]);
    }
    let mut recipe = with_step("test", &["sh", "-c", BUN, "bun", "{tests}"]);
    recipe.steps.iter_mut().find(|s| s.name == "test").unwrap().parser = Some("bun-test".into());
    let extra = match harness {
        Some(body) => Extra::list(json!({ "harness": stub_harness(w, body).config(json!({})) })),
        None => Extra::default(),
    };
    configure(
        w,
        &["c", "a", "d", "b"],
        Extra {
            recipe: Some(recipe),
            ..extra
        },
    );
}

/// What a narrowed attribution says after its reproduction line.
const NARROWED: [&str; 7] = [
    "running test at the merge of c (1 of 4)",
    "running test at the merge of a (2 of 4)",
    "running test at the merge of d (3 of 4)",
    "running test at the merge of b (4 of 4)",
    "running test with b alone on upstream",
    "running test with b and c on upstream (1 of 3)",
    "running test with b and a on upstream (2 of 3)",
];

#[test]
fn a_fixed_build_hands_the_two_clashing_patches_of_four_their_handoffs_from_narrowed_runs() {
    let mut w = world();
    narrowed_clash(&mut w, Some("echo ok > ok.txt"));
    let result = run(&mut w, &["build"]);
    assert_eq!(result.code, 0, "{}", result.all());
    let lines = attribution_lines(&result.err);
    assert_eq!(
        lines[..2],
        [
            "working out which patches the test fix answered",
            "running test on the tree before the fix, only the failing files",
        ]
    );
    assert_eq!(lines[2..], NARROWED);
    assert_eq!(handoffs(&w), ["a.md", "b.md"]);
    assert!(handoff(&w, "a.md").contains("clashes with: b"));
    assert!(handoff(&w, "b.md").contains("clashes with: a"));
}

/// Two steps that fail for the same two of four patches, each fixed by the
/// agent: the second failure is checked against the first one's result, and
/// both patches get the handoff a search of its own gives them (issue #29).
#[test]
fn a_second_step_failing_for_the_same_clash_is_attributed_without_a_search() {
    let mut w = world();
    for name in ["c", "a", "d", "b"] {
        branch(&mut w, name, &[(&format!("{name}.txt"), "x\n")]);
    }
    let fails = |ok: &str| {
        format!(
            "test -f {ok} || ! {{ test -f a.txt && test -f b.txt; }} || {{ echo 'a.txt and b.txt clash'; exit 1; }}"
        )
    };
    let mut recipe = with_step("typecheck", &["sh", "-c", &fails("ok-1.txt")]);
    recipe.steps.iter_mut().find(|s| s.name == "test").unwrap().run = vec!["sh".into(), "-c".into(), fails("ok-2.txt")];
    let extra = harness(
        &w,
        "if [ -e ok-1.txt ]; then echo ok > ok-2.txt; else echo ok > ok-1.txt; fi",
    );
    configure(
        &w,
        &["c", "a", "d", "b"],
        Extra {
            recipe: Some(recipe),
            ..extra
        },
    );
    let result = run(&mut w, &["build"]);
    assert_eq!(result.code, 0, "{}", result.all());
    assert_eq!(handoffs(&w), ["a.md", "b.md"]);
    for (name, other) in [("a", "b"), ("b", "a")] {
        let text = handoff(&w, &format!("{name}.md"));
        assert!(text.contains(&format!("clashes with: {other}")), "{text}");
        for part in ["debaser: fix typecheck (agent)", "debaser: fix test (agent)"] {
            assert!(text.contains(part), "{part}:\n{text}");
        }
    }
    let lines = attribution_lines(&result.err);
    let second = lines.iter().position(|l| l.ends_with("the test fix answered")).unwrap();
    assert_eq!(
        lines[second + 1..],
        [
            "running test on the tree before the fix",
            "running test with b and a on upstream",
            "running test at the merge of b",
            "running test at the merge of d",
            "running test with b alone on upstream",
        ]
    );
}

#[test]
fn a_stop_says_the_same_as_a_fix_apart_from_its_tree_and_names_the_two() {
    let mut w = world();
    narrowed_clash(&mut w, None);
    let result = run(&mut w, &["build"]);
    assert_eq!(result.code, 3, "{}", result.all());
    let lines = attribution_lines(&result.err);
    assert_eq!(
        lines[..2],
        [
            "working out which patches test fails on",
            "running test on the stopped tree, only the failing files",
        ]
    );
    assert_eq!(lines[2..], NARROWED);
    assert!(
        result.all().contains("  Caused by    a and b only together\n"),
        "{}",
        result.all()
    );
    assert_eq!(handoffs(&w), ["a.md", "b.md"]);
    let text = report(&w);
    assert!(text.contains("caused by: a and b only together"), "{text}");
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
    for part in ["- Kind: rebase, build-drift\n", "1. (rebase)", "2. (build-drift)"] {
        assert!(text.contains(part), "{part}:\n{text}");
    }
}
