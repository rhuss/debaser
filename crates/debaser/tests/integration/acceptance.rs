//! Port of `tests/integration/acceptance.test.ts` (see main.rs).

use std::collections::BTreeMap;
use std::fs;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::common::*;

/// Each patch's acceptance result in the latest `result.json`.
fn results(w: &World) -> BTreeMap<String, String> {
    let doc: Value = serde_json::from_str(&read(latest(w).join("result.json"))).unwrap();
    doc["result"]["patches"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| {
            (
                p["display"].as_str().unwrap().to_string(),
                p["acceptance"].as_str().unwrap().to_string(),
            )
        })
        .collect()
}

fn map(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
}

/// The patch list's `acceptance` for a patch.
fn check(run: &[&str], extra: Value) -> Value {
    let mut c = json!({ "run": run });
    for (k, v) in extra.as_object().unwrap() {
        c[k] = v.clone();
    }
    json!({ "acceptance": c })
}

/// `sh -c <script>`.
fn sh(script: &str) -> Vec<&str> {
    vec!["sh", "-c", script]
}

#[test]
fn acceptance_checks_pass_or_fail_by_exit_code_and_output_pattern_from_the_tree_root_with_debaser_artifact() {
    let mut w = world();
    branch(&mut w, "good", &[("good.txt", "good\n")]);
    branch(&mut w, "plain", &[("plain.txt", "plain\n")]);
    let seen = w.root.join("seen-env").display().to_string();
    let script =
        format!("pwd > {seen}; echo \"$DEBASER_ARTIFACT\" >> {seen}; test -f good.txt && echo \"widget 1.2\" >&2");
    configure(
        &w,
        &["good", "plain"],
        Extra::default().patch("good", check(&sh(&script), json!({ "match": "widget \\d+\\.\\d+" }))),
    );
    let result = run(&mut w, &["build"]);
    assert_eq!(result.code, 0, "{}", result.all());
    let text = read(&seen);
    let lines: Vec<&str> = text.trim().split('\n').collect();
    let [cwd, artifact] = lines[..] else {
        panic!("{text}");
    };
    let clone = fs::canonicalize(&w.clone).unwrap();
    assert_eq!(fs::canonicalize(cwd).unwrap(), clone);
    assert_eq!(artifact, clone.join("out/build").display().to_string());
    assert_eq!(results(&w), map(&[("good", "pass"), ("plain", "none")]));
    assert!(!result.out.contains("unverified"), "{}", result.out);
    assert!(!result.out.contains("no acceptance check"), "{}", result.out);
    assert!(read(latest(&w).join("acceptance/good.log")).contains("widget 1.2"));
    let report = read(latest(&w).join("report.md"));
    assert!(report.contains("## Acceptance checks\n\n- good: pass\n\n"), "{report}");
    assert!(state(&w).is_none());
}

#[test]
fn a_build_where_no_patch_has_an_acceptance_check_has_no_acceptance_section_in_the_report() {
    let mut w = world();
    branch(&mut w, "plain", &[("plain.txt", "plain\n")]);
    configure(&w, &["plain"], Extra::default());
    assert_eq!(run(&mut w, &["build"]).code, 0);
    assert_eq!(results(&w), map(&[("plain", "none")]));
    assert!(!read(latest(&w).join("report.md")).contains("## Acceptance checks"));
}

#[test]
fn a_failing_acceptance_check_without_a_harness_stops_with_6_blames_only_its_patch_and_keeps_the_installed_build() {
    let mut w = world();
    branch(&mut w, "good", &[("good.txt", "good\n")]);
    configure(&w, &["good"], Extra::default());
    assert_eq!(run(&mut w, &["build"]).code, 0);
    let installed = read(install_path(&w));
    branch(&mut w, "bad", &[("bad.txt", "bad\n")]);
    branch(&mut w, "other", &[("other.txt", "other\n")]);
    configure(
        &w,
        &["good", "bad", "other"],
        Extra::default()
            .patch(
                "bad",
                check(&sh("echo 'version 0.9'"), json!({ "match": "version 1\\." })),
            )
            .patch("other", check(&sh("exit 3"), json!({ "exit": 3 }))),
    );
    let stopped = run(&mut w, &["build"]);
    assert_eq!(stopped.code, 6, "{}", stopped.all());
    assert!(
        stopped.out.contains("the acceptance check of bad fails"),
        "{}",
        stopped.out
    );
    assert_eq!(handoffs(&w), ["bad.md"]);
    let handoff = read(latest(&w).join("handoffs/bad.md"));
    assert!(handoff.contains("- Kind: acceptance\n"), "{handoff}");
    assert!(handoff.contains("version 0.9"), "{handoff}");
    // The installed build is the last good one.
    assert_eq!(read(install_path(&w)), installed);
    assert_eq!(state(&w).unwrap().phase.name(), "accept");
    let results = results(&w);
    assert_eq!(
        (
            results["good"].as_str(),
            results["bad"].as_str(),
            results["other"].as_str()
        ),
        ("none", "fail", "pass")
    );
}

#[test]
fn an_acceptance_check_that_fails_once_and_passes_when_run_again_is_flaky() {
    let mut w = world();
    branch(&mut w, "a", &[("a.txt", "a\n")]);
    let tried = w.root.join("flaky-tried").display().to_string();
    let script = format!("test -f \"{tried}\" || {{ touch \"{tried}\"; false; }}");
    configure(&w, &["a"], Extra::default().patch("a", check(&sh(&script), json!({}))));
    let result = run(&mut w, &["build"]);
    assert_eq!(result.code, 0, "{}", result.all());
    assert_eq!(results(&w), map(&[("a", "flaky")]));
    assert!(
        result
            .out
            .contains("warning: the acceptance check of a failed once and passed when run again; it may be flaky"),
        "{}",
        result.out
    );
}

#[test]
fn an_acceptance_check_past_its_timeout_fails() {
    let mut w = world();
    branch(&mut w, "slow", &[("slow.txt", "slow\n")]);
    // The TypeScript test slept 30 s and wanted the run done in 20 s; under the
    // parallel load of the test binary a run can take longer than that, so the
    // check sleeps 300 s and the run must end in 150 s: a debaser that waited
    // for it would take at least 600 s (where `run_with` gives up on it).
    configure(
        &w,
        &["slow"],
        Extra::default().patch("slow", check(&["sleep", "300"], json!({ "timeout": 1 }))),
    );
    let started = Instant::now();
    let patient = With {
        timeout: Some(600),
        ..Default::default()
    };
    let result = run_with(&mut w, patient, &["build"]);
    assert_eq!(result.code, 6, "{}", result.all());
    assert!(started.elapsed() < Duration::from_secs(150), "{:?}", started.elapsed());
    assert!(read(latest(&w).join("acceptance/slow.log")).contains("timed out"));
}

#[test]
fn a_harness_fix_for_an_acceptance_check_reruns_every_step_builds_and_reruns_the_checks() {
    let mut w = world();
    branch(&mut w, "feature", &[("feature.txt", "off\n")]);
    let builds = w.root.join("builds-count");
    let h = stub_harness(
        &w,
        "echo \"$DEBASER_TASK\" >> \"$(dirname \"$0\")/tasks\"; cp \"$1\" \"$(dirname \"$0\")/prompt\"; echo on > feature.txt",
    );
    let mut recipe = stub_recipe();
    let build = recipe.steps.iter_mut().find(|s| s.name == "build").unwrap();
    build.run[2] = format!("echo x >> {}; {}", builds.display(), build.run[2]);
    configure(
        &w,
        &["feature"],
        Extra {
            list: json!({ "harness": h.config(json!({})) }),
            recipe: Some(recipe),
            ..Default::default()
        }
        .patch("feature", check(&sh("grep -q on feature.txt"), json!({}))),
    );
    let result = run(&mut w, &["build"]);
    assert_eq!(result.code, 0, "{}", result.all());
    assert_eq!(h.calls(), 1);
    assert_eq!(read(h.bin.join("tasks")), "acceptance\n");
    assert!(read(h.bin.join("prompt")).contains("- Patch: feature"));
    assert_eq!(
        git(&w, &w.clone, &["log", "-1", "--format=%B"]),
        "debaser: fix acceptance feature (agent)\n\nFixed-By: harness"
    );
    assert_eq!(read(&builds).trim().split('\n').count(), 2);
    assert_eq!(results(&w), map(&[("feature", "fixed")]));
    assert_eq!(handoffs(&w), ["feature.md"]);
}

#[test]
fn a_harness_that_cant_fix_an_acceptance_check_ends_with_5_and_acceptance_fixes_count_toward_the_fix_bound() {
    let mut w = world();
    branch(&mut w, "feature", &[("feature.txt", "off\n")]);
    let idle = stub_harness(&w, "true");
    configure(
        &w,
        &["feature"],
        Extra::list(json!({ "harness": idle.config(json!({ "attempts": 2 })) }))
            .patch("feature", check(&["false"], json!({}))),
    );
    let exhausted = run(&mut w, &["build"]);
    assert_eq!(exhausted.code, 5, "{}", exhausted.all());
    assert_eq!(idle.calls(), 2);
    assert!(
        exhausted
            .out
            .contains("the harness could not fix the acceptance check of feature in 2 attempts"),
        "{}",
        exhausted.out
    );
    // continue asks the harness again with a fresh set of attempts (US3-5).
    let again = run(&mut w, &["continue"]);
    assert_eq!(again.code, 5, "{}", again.all());
    assert_eq!(idle.calls(), 4);

    // One attempt per problem, four steps and one check: five fixes in all. Each
    // step needs one fix; the acceptance fix then breaks typecheck, past the bound.
    let mut v = world();
    branch(
        &mut v,
        "four",
        &[
            ("a.txt", "INSTALLX\n"),
            ("b.txt", "BROKEN\n"),
            ("c.txt", "FAILTEST\n"),
            ("d.txt", "BUILDX\n"),
        ],
    );
    let fails = |marker: &str| format!("! grep -rqs {marker} --include=*.txt .");
    let busy = stub_harness(
        &v,
        "for m in INSTALLX BROKEN FAILTEST BUILDX; do f=$(grep -rls --include=*.txt \"$m\" . | head -1); if [ -n \"$f\" ]; then echo fine > \"$f\"; exit 0; fi; done; echo ok > accepted.txt; echo BROKEN > brk.txt",
    );
    let recipe = StubRecipe {
        steps: vec![
            step("install", &sh(&fails("INSTALLX"))),
            step("typecheck", &sh(&fails("BROKEN"))),
            step("test", &sh(&fails("FAILTEST"))),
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
        ..stub_recipe()
    };
    configure(
        &v,
        &["four"],
        Extra {
            list: json!({ "harness": busy.config(json!({ "attempts": 1 })) }),
            recipe: Some(recipe),
            ..Default::default()
        }
        .patch("four", check(&["test", "-f", "accepted.txt"], json!({}))),
    );
    // About forty step and harness runs: under the parallel load of the whole
    // test binary this build can take longer than `run`'s 120 s.
    let patient = With {
        timeout: Some(600),
        ..Default::default()
    };
    let bounded = run_with(&mut v, patient, &["build"]);
    assert_eq!(bounded.code, 5, "{}", bounded.all());
    assert_eq!(busy.calls(), 5);
    assert!(
        bounded
            .out
            .contains("typecheck fails again after the harness's 5 fixes"),
        "{}",
        bounded.out
    );
}

#[test]
fn an_invalid_acceptance_pattern_is_refused_when_the_patch_list_loads_naming_the_patch() {
    let mut w = world();
    configure(
        &w,
        &["mine"],
        Extra::default().patch("mine", check(&["true"], json!({ "match": "(" }))),
    );
    let result = run(&mut w, &["list"]);
    assert_eq!(result.code, 1, "{}", result.all());
    assert!(
        result
            .err
            .contains("patches[0] (mine): acceptance.match is not a valid regular expression"),
        "{}",
        result.err
    );
}

#[test]
fn a_patch_skipped_as_merged_or_contained_runs_no_acceptance_check_and_is_reported_as_skipped() {
    let mut w = world();
    branch(&mut w, "lower", &[("lower.txt", "lower\n")]);
    let clone = w.clone.display().to_string();
    git(&w, &w.seed, &["fetch", "-q", &clone, "lower"]);
    git(&w, &w.seed, &["merge", "-q", "--no-edit", "FETCH_HEAD"]);
    git(&w, &w.seed, &["push", "-q", "origin", "main"]);
    let ran = w.root.join("ran");
    let script = format!("touch {}", ran.display());
    configure(
        &w,
        &["lower"],
        Extra::default().patch("lower", check(&sh(&script), json!({}))),
    );
    let result = run(&mut w, &["build"]);
    assert_eq!(result.code, 0, "{}", result.all());
    assert!(!ran.exists());
    assert_eq!(results(&w), map(&[("lower", "skipped")]));
}

#[test]
fn continue_after_an_acceptance_stop_commits_the_users_fix_and_checks_again() {
    let mut w = world();
    branch(&mut w, "feature", &[("feature.txt", "off\n")]);
    configure(
        &w,
        &["feature"],
        Extra::default().patch("feature", check(&sh("grep -q on feature.txt"), json!({}))),
    );
    assert_eq!(run(&mut w, &["build"]).code, 6);
    fs::write(w.clone.join("feature.txt"), "on\n").unwrap();
    let resumed = run(&mut w, &["continue"]);
    assert_eq!(resumed.code, 0, "{}", resumed.all());
    assert_eq!(
        git(&w, &w.clone, &["log", "-1", "--format=%s"]),
        "debaser: fix acceptance feature (user)"
    );
    assert_eq!(results(&w), map(&[("feature", "pass")]));
}

#[test]
fn a_fix_that_leaves_an_acceptance_check_failing_uses_up_one_of_its_attempts() {
    let mut w = world();
    branch(&mut w, "feature", &[("feature.txt", "off\n")]);
    let h = stub_harness(&w, "echo x >> tries.txt");
    configure(
        &w,
        &["feature"],
        Extra::list(json!({ "harness": h.config(json!({ "attempts": 2 })) }))
            .patch("feature", check(&["false"], json!({}))),
    );
    let result = run(&mut w, &["build"]);
    assert_eq!(result.code, 5, "{}", result.all());
    assert_eq!(h.calls(), 2);
    assert!(result.out.contains("in 2 attempts"), "{}", result.out);
}

/// Spec 007: an acceptance check's harness that fails to run gets the
/// harness's own prompt to run by hand; no fix prompt is written for it.
#[test]
fn a_failing_harness_at_an_acceptance_check_offers_its_own_call_to_run_by_hand() {
    let mut w = world();
    branch(&mut w, "feature", &[("feature.txt", "off\n")]);
    let h = stub_harness(&w, "echo 'segfault at 0x0' >&2; exit 2");
    configure(
        &w,
        &["feature"],
        Extra::list(json!({ "harness": h.config(json!({ "attempts": 2 })) }))
            .patch("feature", check(&["false"], json!({}))),
    );
    let stopped = run(&mut w, &["build"]);
    assert_eq!(stopped.code, 5, "{}", stopped.all());
    let out = &stopped.out;
    assert!(
        out.starts_with("debaser stopped: the harness could not fix the acceptance check of feature\n  the harness exited 2. It said: segfault at 0x0\n"),
        "{out}"
    );
    let fix = out
        .lines()
        .skip_while(|l| *l != "  To fix it:")
        .nth(1)
        .unwrap_or_else(|| panic!("no fix block in {out}"));
    let cmd = h.path.display().to_string();
    assert!(
        fix.starts_with(&format!(
            "    cd {} && ( export DEBASER_TASK=acceptance DEBASER_PROMPT=",
            w.clone.display()
        )),
        "{fix}"
    );
    assert!(fix.contains(&format!(" {cmd} ")), "{fix}");
    let prompt = fix
        .split_whitespace()
        // The env assignments (DEBASER_TASK=, DEBASER_PROMPT=) are not paths;
        // a path containing '=' stays a candidate.
        .find(|t| t.ends_with("-acceptance.md") && !t.starts_with("DEBASER_"))
        .unwrap_or_else(|| panic!("no acceptance prompt in {fix}"));
    assert!(std::path::Path::new(prompt).is_file(), "{prompt}");
    let log = out
        .lines()
        .find(|l| l.starts_with("  Harness log  "))
        .expect("a harness log");
    assert_eq!(
        log.trim_end().strip_suffix(".log"),
        Some(&format!("  Harness log  {}", &prompt[..prompt.len() - 3])[..])
    );
    assert!(!out.contains("Or let an agent do it"), "{out}");
}
