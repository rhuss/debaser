//! Publishing builds to an append-only branch (spec 009): the publish
//! target, `build --publish`, consent for commits debaser did not publish,
//! the publish commit message, `status`, reports and `debaser publish`.

#![allow(unused_imports)]

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::common::*;

/// The machine-readable result of the latest run (inside `result.json`'s envelope).
fn result_doc(w: &World) -> Value {
    let doc: Value = serde_json::from_str(&read(latest(w).join("result.json"))).unwrap();
    doc["result"].clone()
}

/// The commit `downstream/main` (or `branch` of `bare`) points at, or `None`.
fn published_in(w: &World, bare: &Path, branch: &str) -> Option<String> {
    let line = ls_remote(w, bare, branch);
    line.split('\t').next().filter(|s| !s.is_empty()).map(str::to_string)
}

fn published(w: &World) -> Option<String> {
    published_in(w, &downstream(w), "main")
}

/// The parents of `commit`, in order.
fn parents(w: &World, commit: &str) -> Vec<String> {
    git(w, &w.clone, &["log", "-1", "--format=%P", commit])
        .split(' ')
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect()
}

fn tree(w: &World, rev: &str) -> String {
    git(w, &w.clone, &["rev-parse", &format!("{rev}^{{tree}}")])
}

/// The value of trailer `key` in `commit`'s message.
fn trailer(w: &World, commit: &str, key: &str) -> String {
    git(
        w,
        &w.clone,
        &[
            "log",
            "-1",
            &format!("--format=%(trailers:key={key},valueonly,unfold)"),
            commit,
        ],
    )
}

/// The integration branch's tip.
fn build_tip(w: &World) -> String {
    tip(w, "refs/heads/debaser").expect("a build")
}

fn short(sha: &str) -> &str {
    &sha[..7]
}

fn is_ancestor(w: &World, a: &str, b: &str) -> bool {
    try_git(w, &w.clone, &["merge-base", "--is-ancestor", a, b]).is_some()
}

/// SC-001 and SC-002 for the publish now at `downstream/main`: its content is
/// `build`'s, its parents are `before` (when the branch had a head) and
/// `build`, so the old head stays reachable. The publish commit.
fn assert_published(w: &World, before: Option<&str>, build: &str) -> String {
    let head = published(w).expect("downstream/main exists");
    let mut want: Vec<String> = before.map(String::from).into_iter().collect();
    want.push(build.to_string());
    assert_eq!(parents(w, &head), want);
    assert_eq!(tree(w, &head), tree(w, build));
    if let Some(before) = before {
        assert!(is_ancestor(w, before, &head));
    }
    head
}

/// A world with own branch `mine` in the list and the publish target `downstream/main`.
fn publishing() -> World {
    let mut w = world();
    branch(&mut w, "mine", &[("mine.txt", "mine\n")]);
    configure(&w, &["mine"], Extra::default());
    downstream(&w);
    set_publish(&w, Some("downstream"), "main");
    w
}

/// A hook in `bare` that refuses every push, as a protected branch does.
fn protect(bare: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let hook = bare.join("hooks/pre-receive");
    fs::create_dir_all(hook.parent().unwrap()).unwrap();
    fs::write(&hook, "#!/bin/sh\necho 'main is protected' >&2\nexit 1\n").unwrap();
    fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
}

#[test]
fn a_first_publish_creates_the_branch_with_the_build_as_its_only_parent_and_the_trailers() {
    let mut w = publishing();
    let r = run(&mut w, &["build", "--publish"]);
    assert_eq!(r.code, 0, "{}", r.all());
    let build = build_tip(&w);
    let head = published(&w).expect("downstream/main exists");
    assert!(
        r.out.contains(&format!(
            "published {} to downstream/main as {}",
            short(&build),
            short(&head)
        )),
        "{}",
        r.out
    );
    assert!(
        r.err
            .contains(&format!("publishing {} to downstream/main", short(&build))),
        "{}",
        r.err
    );
    assert_eq!(parents(&w, &head), std::slice::from_ref(&build));
    assert_eq!(tree(&w, &head), tree(&w, &build));
    assert_eq!(trailer(&w, &head, "Debaser-Build"), build);
    assert_eq!(trailer(&w, &head, "Debaser-Branch"), "debaser");
    assert_eq!(trailer(&w, &head, "Debaser-Upstream"), UPSTREAM_REPO);
    // The remote-tracking ref is current without a fetch.
    assert_eq!(tip(&w, "refs/remotes/downstream/main"), Some(head));
}

#[test]
fn the_next_publish_is_a_fast_forward_with_the_old_head_and_the_build_as_parents_and_an_unchanged_one_pushes_nothing() {
    let mut w = publishing();
    assert_eq!(run(&mut w, &["build", "--publish"]).code, 0);
    let old = published(&w).unwrap();
    upstream_moves(&mut w, &[("up.txt", "up\n")]);
    let r = run(&mut w, &["build", "--publish"]);
    assert_eq!(r.code, 0, "{}", r.all());
    let build = build_tip(&w);
    let new = published(&w).unwrap();
    assert_ne!(new, old);
    // SC-001, SC-002: the old head stays reachable; the content is the build's.
    assert_eq!(parents(&w, &new), [old.clone(), build.clone()]);
    assert_eq!(tree(&w, &new), tree(&w, &build));
    assert!(is_ancestor(&w, &old, &new));
    // Nothing changed: nothing is pushed (SC-004).
    let again = run(&mut w, &["build", "--publish"]);
    assert_eq!(again.code, 0, "{}", again.all());
    assert!(
        again
            .out
            .contains("downstream/main already holds this build; nothing to publish"),
        "{}",
        again.out
    );
    assert_eq!(published(&w), Some(new));
}

#[test]
fn publish_and_adopt_without_a_target_are_refused_naming_the_setting() {
    let mut w = world();
    branch(&mut w, "mine", &[("mine.txt", "mine\n")]);
    configure(&w, &["mine"], Extra::default());
    for flag in ["--publish", "--adopt"] {
        let r = run(&mut w, &["build", flag]);
        assert_eq!(r.code, 1, "{flag}: {}", r.all());
        assert!(
            r.err.contains("--publish needs a publish target in ")
                && r.err
                    .contains("patches.json (\"publish\": {\"remote\": ..., \"branch\": ...})"),
            "{flag}: {}",
            r.err
        );
        assert_eq!(tip(&w, "refs/heads/debaser"), None, "{flag}");
    }
    // A plain build is as before: no publication in the result.
    assert_eq!(run(&mut w, &["build"]).code, 0);
    assert!(result_doc(&w).get("publication").is_none());
}

#[test]
fn a_headless_build_without_publish_does_not_publish_and_says_how() {
    let mut w = publishing();
    let r = run(&mut w, &["build"]);
    assert_eq!(r.code, 0, "{}", r.all());
    assert!(
        r.out
            .contains("not published: run debaser publish, or build --publish next time"),
        "{}",
        r.out
    );
    assert_eq!(published(&w), None);
}

#[test]
fn on_a_terminal_a_build_asks_whether_to_publish_yes_publishes_no_declines() {
    let mut w = publishing();
    let yes = run_with(&mut w, With::answers(&["y"]), &["build"]);
    assert_eq!(yes.code, 0, "{}", yes.all());
    let build = build_tip(&w);
    assert!(
        yes.out
            .contains(&format!("Publish {} to downstream/main? [y/N]", short(&build))),
        "{}",
        yes.out
    );
    let head = assert_published(&w, None, &build);
    upstream_moves(&mut w, &[("up.txt", "up\n")]);
    let no = run_with(&mut w, With::answers(&["n"]), &["build"]);
    assert_eq!(no.code, 0, "{}", no.all());
    assert!(no.out.contains("not published: you declined"), "{}", no.out);
    assert_eq!(published(&w), Some(head));
}

/// FR-021: the publish stage and its timing start only when a publish begins:
/// at once with `--publish`, after a yes on a terminal, never after a no.
#[test]
fn the_publish_stage_and_its_timing_start_only_when_a_publish_begins() {
    let mut w = publishing();
    let events = w.root.join("publish.events");
    let asked = |answer: &str| With {
        answers: Some(vec![answer.into()]),
        env: vec![("DEBASER_TEST_EVENTS".into(), events.display().to_string())],
        ..Default::default()
    };
    // The publish stage's states in the run's events.
    let stages = |path: &Path| -> Vec<String> {
        fs::read_to_string(path)
            .unwrap_or_default()
            .lines()
            .map(|l| serde_json::from_str::<Value>(l).unwrap())
            .filter(|e| e["t"] == "stage" && e["stage"] == "publish")
            .map(|e| e["state"].as_str().unwrap_or("").to_string())
            .collect()
    };
    let timed = |w: &World| read(w.dir().join("timings.json")).contains("\"publish\"");
    let no = run_with(&mut w, asked("n"), &["build"]);
    assert_eq!(no.code, 0, "{}", no.all());
    assert_eq!(result_doc(&w)["publication"]["outcome"], "declined");
    assert_eq!(stages(&events), Vec::<String>::new());
    assert!(!timed(&w));
    let _ = fs::remove_file(&events);
    let yes = run_with(&mut w, asked("y"), &["build"]);
    assert_eq!(yes.code, 0, "{}", yes.all());
    assert_eq!(result_doc(&w)["publication"]["outcome"], "published");
    assert_eq!(stages(&events), ["start", "done"]);
    assert!(timed(&w));
}

#[test]
fn a_rejected_push_ends_with_1_after_the_artifact_is_installed_and_leaves_the_branch_alone() {
    let mut w = publishing();
    protect(&downstream(&w));
    let r = run(&mut w, &["build", "--publish"]);
    assert_eq!(r.code, 1, "{}", r.all());
    assert!(r.out.contains("publish to downstream/main failed: "), "{}", r.out);
    assert!(r.out.contains("main is protected"), "{}", r.out);
    assert!(install_path(&w).exists());
    assert!(state(&w).is_none());
    assert_eq!(published(&w), None);
    let doc = result_doc(&w);
    assert_eq!(
        (&doc["outcome"], &doc["exitCode"]),
        (&json!("failed"), &json!(1)),
        "{doc}"
    );
    // The build stands: the next build publishes once the branch takes pushes.
    fs::remove_file(downstream(&w).join("hooks/pre-receive")).unwrap();
    let again = run(&mut w, &["build", "--publish"]);
    assert_eq!(again.code, 0, "{}", again.all());
    assert_published(&w, None, &build_tip(&w));
}

#[test]
fn a_missing_committer_identity_fails_the_publish_naming_it_and_the_build_stands() {
    // No patches: merging needs an identity too, the publish commit is the only commit.
    let mut w = world();
    configure(&w, &[], Extra::default());
    downstream(&w);
    set_publish(&w, Some("downstream"), "main");
    // No identity anywhere: git would guess one from the user and host names.
    for key in ["user.name", "user.email"] {
        git(&w, &w.clone, &["config", "--unset", key]);
    }
    let r = run(&mut w, &["build", "--publish"]);
    assert_eq!(r.code, 1, "{}", r.all());
    assert!(r.out.contains("publish to downstream/main failed: "), "{}", r.out);
    assert!(r.out.contains("user.name") && r.out.contains("user.email"), "{}", r.out);
    assert!(install_path(&w).exists());
    assert_eq!(published(&w), None);
    // A name configured and the address in EMAIL, as git itself takes them, is an identity.
    git(&w, &w.clone, &["config", "user.name", "CI"]);
    let r = run_with(
        &mut w,
        With {
            env: vec![("EMAIL".into(), "ci@example.invalid".into())],
            ..Default::default()
        },
        &["build", "--publish"],
    );
    assert_eq!(r.code, 0, "{}", r.all());
    let head = published(&w).unwrap();
    assert_eq!(
        git(&w, &w.clone, &["log", "-1", "--format=%an <%ae>", &head]),
        "CI <ci@example.invalid>"
    );
}

#[test]
fn a_stopped_run_publishes_only_once_continue_finishes_it() {
    let mut w = world();
    branch(&mut w, "mine", &[("mine.txt", "mine\n")]);
    branch(&mut w, "bad", &[("bad.txt", "BROKEN\n")]);
    configure(&w, &["mine", "bad"], Extra::default());
    downstream(&w);
    set_publish(&w, Some("downstream"), "main");
    let stopped = run(&mut w, &["build", "--publish"]);
    assert_eq!(stopped.code, 3, "{}", stopped.all());
    assert_eq!(published(&w), None);
    let kept = state(&w)
        .unwrap()
        .publish
        .expect("the publish choice is kept with the run");
    assert!(kept.requested && !kept.adopt);
    // The saved consent is bound to the target it named: the target cannot be
    // changed or removed while the run is stopped, so `continue` cannot
    // publish to a different one without asking again (FR-006).
    let list = dir_of(&w).join("patches.json");
    let before = read(&list);
    for args in [
        vec!["config", "set", "publish.branch", "other"],
        vec!["config", "set", "publish.remote", "origin"],
        vec!["config", "unset", "publish.branch"],
        vec!["config", "unset", "publish.remote"],
    ] {
        let r = run(&mut w, &args);
        assert_eq!(r.code, 1, "{args:?}: {}", r.all());
        assert!(
            r.err.contains("a run is stopped or in progress"),
            "{args:?}: {}",
            r.all()
        );
        assert_eq!(read(&list), before, "{args:?}");
    }
    fs::remove_file(w.clone.join("bad.txt")).unwrap();
    let fixed = run(&mut w, &["continue"]);
    assert_eq!(fixed.code, 0, "{}", fixed.all());
    assert_published(&w, None, &build_tip(&w));
}

#[test]
fn build_push_publish_does_both() {
    let mut w = publishing();
    let r = run(&mut w, &["build", "--push", "--publish"]);
    assert_eq!(r.code, 0, "{}", r.all());
    assert!(r.out.contains("pushed debaser to origin"), "{}", r.out);
    assert!(r.out.contains("to downstream/main as "), "{}", r.out);
    assert!(ls_remote(&w, &fork(&w), "debaser").starts_with(&build_tip(&w)));
    assert_published(&w, None, &build_tip(&w));
}

/// `build --push --publish`: a failure of either ends the run with exit 1
/// after the install, names the one that failed, and the other still happens.
#[test]
fn build_push_publish_names_the_side_that_failed_and_does_the_other() {
    let mut w = publishing();
    protect(&fork(&w));
    let r = run(&mut w, &["build", "--push", "--publish"]);
    assert_eq!(r.code, 1, "{}", r.all());
    // Spec 013, FR-008: the build branch's failure with its reason and `debaser push`.
    assert!(r.out.contains("push of debaser to origin failed: "), "{}", r.out);
    assert!(r.out.contains("\n  retry: debaser push debaser\n"), "{}", r.out);
    assert!(!r.out.contains("publish to downstream/main failed"), "{}", r.out);
    assert!(install_path(&w).exists());
    let head = assert_published(&w, None, &build_tip(&w));
    let doc = result_doc(&w);
    assert_eq!(
        (
            &doc["exitCode"],
            &doc["publication"]["outcome"],
            &doc["publication"]["commit"]
        ),
        (&json!(1), &json!("published"), &json!(head)),
        "{doc}"
    );
    // The other way round: the integration branch is pushed, the publish fails.
    fs::remove_file(fork(&w).join("hooks/pre-receive")).unwrap();
    protect(&downstream(&w));
    upstream_moves(&mut w, &[("up.txt", "up\n")]);
    let r = run(&mut w, &["build", "--push", "--publish"]);
    assert_eq!(r.code, 1, "{}", r.all());
    assert!(r.out.contains("publish to downstream/main failed: "), "{}", r.out);
    assert!(r.out.contains("pushed debaser to origin"), "{}", r.out);
    assert!(ls_remote(&w, &fork(&w), "debaser").starts_with(&build_tip(&w)));
    assert_eq!(published(&w), Some(head));
    assert_eq!(result_doc(&w)["publication"]["outcome"], "failed");
}

#[test]
fn without_a_remote_the_target_is_origin() {
    let mut w = world();
    branch(&mut w, "mine", &[("mine.txt", "mine\n")]);
    configure(&w, &["mine"], Extra::default());
    set_publish(&w, None, "main");
    let fork = fork(&w);
    let before = published_in(&w, &fork, "main").unwrap();
    // origin's main holds upstream's first commit, which debaser did not publish: taken over with consent.
    let r = run(&mut w, &["build", "--adopt"]);
    assert_eq!(r.code, 0, "{}", r.all());
    assert!(r.out.contains("to origin/main as "), "{}", r.out);
    let head = published_in(&w, &fork, "main").unwrap();
    assert_eq!(parents(&w, &head), [before, build_tip(&w)]);
    upstream_moves(&mut w, &[("up.txt", "up\n")]);
    let again = run(&mut w, &["build", "--publish"]);
    assert_eq!(again.code, 0, "{}", again.all());
    assert_eq!(parents(&w, &published_in(&w, &fork, "main").unwrap())[0], head);
}

#[test]
fn a_failing_after_build_command_stays_a_warning_and_the_build_is_published() {
    let mut w = world();
    branch(&mut w, "mine", &[("mine.txt", "mine\n")]);
    let recipe = StubRecipe {
        after_install: Some(vec!["sh".into(), "-c".into(), "exit 1".into()]),
        ..stub_recipe()
    };
    configure(&w, &["mine"], Extra::recipe(recipe));
    downstream(&w);
    set_publish(&w, Some("downstream"), "main");
    let r = run(&mut w, &["build", "--publish"]);
    assert_eq!(r.code, 0, "{}", r.all());
    assert!(r.out.contains("the after-build command failed"), "{}", r.out);
    assert_published(&w, None, &build_tip(&w));
}

/// What is published is the build every step and check passed, even when
/// the after-build command commits on the integration branch (SC-002).
#[test]
fn an_after_build_command_that_commits_does_not_change_what_is_published() {
    let mut w = world();
    branch(&mut w, "mine", &[("mine.txt", "mine\n")]);
    let recipe = StubRecipe {
        after_install: Some(vec![
            "sh".into(),
            "-c".into(),
            "echo hook > hook.txt && git add hook.txt && git commit -q -m 'by the hook'".into(),
        ]),
        ..stub_recipe()
    };
    configure(&w, &["mine"], Extra::recipe(recipe));
    downstream(&w);
    set_publish(&w, Some("downstream"), "main");
    let r = run(&mut w, &["build", "--publish"]);
    assert_eq!(r.code, 0, "{}", r.all());
    let checked = git(&w, &w.clone, &["rev-parse", "debaser~1"]);
    assert_eq!(
        git(&w, &w.clone, &["log", "-1", "--format=%s", "debaser"]),
        "by the hook"
    );
    let publish = published(&w).unwrap();
    assert_eq!(parents(&w, &publish), std::slice::from_ref(&checked));
    assert_eq!(tree(&w, &publish), tree(&w, &checked));
    assert_eq!(trailer(&w, &publish, "Debaser-Build"), checked);
}

/// FR-008 with an after-build command that commits: `debaser publish`
/// accepts the build it finished (the tip `refs/debaser/last_build` names)
/// and publishes the build every check passed (SC-002); so does it after a
/// rollback to such a build.
#[test]
fn publish_accepts_a_build_whose_after_build_command_committed() {
    let mut w = world();
    branch(&mut w, "mine", &[("mine.txt", "mine\n")]);
    let recipe = StubRecipe {
        after_install: Some(vec![
            "sh".into(),
            "-c".into(),
            "echo $$ > hook.txt && git add hook.txt && git commit -q -m 'by the hook'".into(),
        ]),
        ..stub_recipe()
    };
    configure(&w, &["mine"], Extra::recipe(recipe));
    downstream(&w);
    set_publish(&w, Some("downstream"), "main");
    assert_eq!(run(&mut w, &["build"]).code, 0);
    let (first, checked) = (build_tip(&w), git(&w, &w.clone, &["rev-parse", "debaser~1"]));
    assert_eq!(tip(&w, "refs/debaser/last_build"), Some(first.clone()));
    let r = run(&mut w, &["publish"]);
    assert_eq!(r.code, 0, "{}", r.all());
    let head = assert_published(&w, None, &checked);
    assert_eq!(trailer(&w, &head, "Debaser-Build"), checked);
    // The next build, rolled back: the restored build is the one publish takes.
    upstream_moves(&mut w, &[("up.txt", "up\n")]);
    assert_eq!(run(&mut w, &["build", "--publish"]).code, 0);
    let second = published(&w).unwrap();
    let back = run(&mut w, &["rollback"]);
    assert_eq!(back.code, 0, "{}", back.all());
    assert!(
        back.out.contains("run debaser publish to publish this one"),
        "{}",
        back.out
    );
    assert_eq!(build_tip(&w), first);
    let r = run(&mut w, &["publish"]);
    assert_eq!(r.code, 0, "{}", r.all());
    assert_published(&w, Some(&second), &checked);
}

#[test]
fn a_build_whose_artifact_was_not_installed_is_not_published() {
    let mut w = world();
    branch(&mut w, "mine", &[("mine.txt", "mine\n")]);
    // The build step writes no build output, so nothing is installed.
    configure(&w, &["mine"], Extra::recipe(with_step("build", &["true"])));
    downstream(&w);
    set_publish(&w, Some("downstream"), "main");
    let r = run(&mut w, &["build", "--publish"]);
    assert_eq!(r.code, 1, "{}", r.all());
    assert!(r.out.contains("nothing was installed"), "{}", r.out);
    assert!(
        r.out.contains(
            "publish to downstream/main failed: the build output was not installed, so the build is not published"
        ),
        "{}",
        r.out
    );
    assert_eq!(published(&w), None);
    // The publish stage still ran, as a failed one (FR-021).
    let timings = std::fs::read_to_string(w.dir().join("timings.json")).unwrap();
    assert!(timings.contains("\"publish\""), "{timings}");
    // Not recorded as a finished build either: `debaser publish` refuses it.
    assert_eq!(tip(&w, "refs/debaser/last_build"), None);
    let later = run(&mut w, &["publish"]);
    assert_eq!(later.code, 1, "{}", later.all());
}

#[test]
fn on_a_terminal_an_unreachable_publish_remote_means_no_question_and_not_requested() {
    let mut w = publishing();
    let nowhere = w.root.join("nowhere/missing.git").display().to_string();
    git(&w, &w.clone, &["remote", "set-url", "downstream", &nowhere]);
    let r = run_with(&mut w, With::answers(&["y"]), &["build"]);
    assert_eq!(r.code, 0, "{}", r.all());
    assert!(!r.out.contains("Publish "), "{}", r.out);
    assert!(r.out.contains("cannot fetch downstream/main"), "{}", r.out);
    assert_eq!(published(&w), None);
    let p = &result_doc(&w)["publication"];
    assert_eq!(p["outcome"], "not-requested", "{p}");
    assert!(
        p["reason"]
            .as_str()
            .is_some_and(|r| r.starts_with("cannot fetch downstream/main: ")),
        "{p}"
    );
}

#[test]
fn rebase_and_continue_take_neither_publish_nor_adopt() {
    let mut w = publishing();
    for verb in ["rebase", "continue"] {
        for flag in ["--publish", "--adopt"] {
            let r = run(&mut w, &[verb, flag]);
            assert_eq!(r.code, 1, "{verb} {flag}: {}", r.all());
            assert!(
                r.err.contains(&format!("unexpected {flag}")),
                "{verb} {flag}: {}",
                r.err
            );
        }
    }
}

#[test]
fn a_target_that_is_upstream_or_the_integration_branch_is_refused_before_anything_changes() {
    let mut w = world();
    branch(&mut w, "mine", &[("mine.txt", "mine\n")]);
    branch(&mut w, "bad", &[("bad.txt", "BROKEN\n")]);
    configure(&w, &["mine"], Extra::default());
    set_publish(&w, Some("upstream"), "main");
    let r = run(&mut w, &["build", "--publish"]);
    assert_eq!(r.code, 1, "{}", r.all());
    assert!(
        r.err
            .contains("publish target upstream/main is the upstream branch; nothing was changed"),
        "{}",
        r.err
    );
    assert_eq!(tip(&w, "refs/heads/debaser"), None);
    set_publish(&w, None, "debaser");
    let r = run(&mut w, &["build"]);
    assert_eq!(r.code, 1, "{}", r.all());
    assert!(
        r.err.contains(
            "publish target origin/debaser is the integration branch, which --push force-pushes; nothing was changed"
        ),
        "{}",
        r.err
    );
    // A remote named anything whose push URL is the upstream repository.
    downstream(&w);
    let upstream = w.upstream.display().to_string();
    git(&w, &w.clone, &["remote", "set-url", "--push", "downstream", &upstream]);
    set_publish(&w, Some("downstream"), "main");
    for args in [&["build", "--publish"][..], &["rebase"]] {
        let r = run(&mut w, args);
        assert_eq!(r.code, 1, "{args:?}: {}", r.all());
        assert!(r.err.contains("; nothing was changed"), "{args:?}: {}", r.err);
        assert!(r.err.contains("is the upstream branch"), "{args:?}: {}", r.err);
    }
    assert_eq!(tip(&w, "refs/heads/debaser"), None);
    assert_eq!(ls_remote(&w, &w.upstream, "debaser"), "");
    // `list` and `status` still run and show the target to fix.
    for verb in ["list", "status"] {
        let r = run(&mut w, &[verb]);
        assert_eq!(r.code, 0, "{verb}: {}", r.all());
        assert!(r.out.contains("publish downstream/main"), "{verb}: {}", r.out);
    }
    // `continue` of a stopped run refuses it too, and the run stays as it was.
    edit_list(&w, |l| {
        l.remove("publish");
    });
    configure(&w, &["mine", "bad"], Extra::default());
    assert_eq!(run(&mut w, &["build"]).code, 3);
    let before = state(&w).unwrap();
    set_publish(&w, Some("downstream"), "main");
    let r = run(&mut w, &["continue"]);
    assert_eq!(r.code, 1, "{}", r.all());
    assert!(r.err.contains("; nothing was changed"), "{}", r.err);
    assert_eq!(state(&w).unwrap().phase, before.phase);
}

static BY_HAND: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// `n` commits pushed by hand onto `downstream/main` (someone else's
/// changes), each adding `<prefix><i>.txt` with the subject `<subject> <i>`
/// (just `<subject>` for one); the newest commit.
fn push_by_hand(w: &World, n: usize, prefix: &str, subject: &str) -> String {
    let bare = downstream(w).display().to_string();
    let work = w.root.join(format!(
        "by-hand-{}",
        BY_HAND.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    git(w, &w.root, &["clone", "-q", &bare, &work.display().to_string()]);
    for i in 1..=n {
        let file = if n == 1 {
            format!("{prefix}.txt")
        } else {
            format!("{prefix}{i}.txt")
        };
        write(&work, &[(&file, "by hand\n")]);
        let message = if n == 1 {
            subject.to_string()
        } else {
            format!("{subject} {i}")
        };
        git(w, &work, &["add", "-A"]);
        git(
            w,
            &work,
            &[
                "-c",
                "user.name=Someone",
                "-c",
                "user.email=someone@example.invalid",
                "commit",
                "-q",
                "-m",
                &message,
            ],
        );
    }
    git(w, &work, &["push", "-q", "origin", "HEAD:main"]);
    git(w, &work, &["rev-parse", "HEAD"])
}

/// `downstream/main` seeded with upstream's main, as a branch debaser never published to.
fn seed_downstream(w: &World) {
    downstream(w);
    git(
        w,
        &w.clone,
        &["push", "-q", "downstream", "refs/remotes/upstream/main:refs/heads/main"],
    );
}

/// Where `reports/latest` points, if anywhere.
fn latest_link(w: &World) -> Option<PathBuf> {
    fs::read_link(latest(w)).ok()
}

#[test]
fn a_commit_pushed_by_hand_stops_a_headless_build_before_any_patch_is_fetched() {
    let mut w = publishing();
    assert_eq!(run(&mut w, &["build", "--publish"]).code, 0);
    let hotfix = push_by_hand(&w, 1, "hotfix", "hotfix: bump the base image");
    let (before, report) = (build_tip(&w), latest_link(&w));
    let r = run(&mut w, &["build", "--publish"]);
    assert_eq!(r.code, 1, "{}", r.all());
    assert!(
        r.err
            .contains("debaser: downstream/main has 1 commit debaser did not publish:"),
        "{}",
        r.err
    );
    assert!(
        r.err
            .contains(&format!("  {} hotfix: bump the base image", short(&hotfix))),
        "{}",
        r.err
    );
    assert!(
        r.err.contains(
            "  add their change as a patch, or run build --adopt to publish over them (it lists what the build changes first)"
        ),
        "{}",
        r.err
    );
    assert!(!r.err.contains("fetching mine"), "{}", r.err);
    // Nothing changed: no run, no report, the build and the published branch as they were.
    assert!(state(&w).is_none());
    assert_eq!(latest_link(&w), report);
    assert_eq!(build_tip(&w), before);
    assert_eq!(published(&w), Some(hotfix));
}

#[test]
fn a_branch_debaser_never_published_to_is_refused_with_what_upstream_lacks_and_more_than_20_are_counted() {
    let mut w = world();
    branch(&mut w, "mine", &[("mine.txt", "mine\n")]);
    configure(&w, &["mine"], Extra::default());
    seed_downstream(&w);
    set_publish(&w, Some("downstream"), "main");
    let newest = push_by_hand(&w, 23, "theirs", "their change");
    let r = run(&mut w, &["build", "--publish"]);
    assert_eq!(r.code, 1, "{}", r.all());
    assert!(
        r.err.contains(
            "debaser: debaser never published to downstream/main; it has 23 commits that upstream does not contain:"
        ),
        "{}",
        r.err
    );
    assert!(
        r.err.contains(&format!("  {} their change 23\n", short(&newest))),
        "{}",
        r.err
    );
    assert!(
        r.err.contains("  their change 4\n") || r.err.contains(" their change 4\n"),
        "{}",
        r.err
    );
    assert!(!r.err.contains(" their change 3\n"), "{}", r.err);
    assert!(r.err.contains("  and 3 more\n"), "{}", r.err);
    assert_eq!(tip(&w, "refs/heads/debaser"), None);
}

#[test]
fn a_branch_whose_commits_upstream_contains_still_needs_consent() {
    let mut w = world();
    branch(&mut w, "mine", &[("mine.txt", "mine\n")]);
    configure(&w, &["mine"], Extra::default());
    seed_downstream(&w);
    set_publish(&w, Some("downstream"), "main");
    let head = published(&w).unwrap();
    let r = run(&mut w, &["build", "--publish"]);
    assert_eq!(r.code, 1, "{}", r.all());
    assert!(
        r.err.contains(&format!(
            "debaser: debaser never published to downstream/main; its head {} is not a debaser publish\n  add their change as a patch",
            short(&head)
        )),
        "{}",
        r.err
    );
    assert_eq!(published(&w), Some(head));
}

#[test]
fn adopt_lists_the_commits_and_the_changes_publishes_over_them_and_the_next_publish_needs_no_consent() {
    let mut w = publishing();
    assert_eq!(run(&mut w, &["build", "--publish"]).code, 0);
    let hotfix = push_by_hand(&w, 1, "hotfix", "hotfix: bump the base image");
    let r = run(&mut w, &["build", "--adopt"]);
    assert_eq!(r.code, 0, "{}", r.all());
    assert!(
        r.err.contains("downstream/main has 1 commit debaser did not publish:"),
        "{}",
        r.err
    );
    assert!(
        r.err
            .contains(&format!("{} hotfix: bump the base image", short(&hotfix))),
        "{}",
        r.err
    );
    assert!(
        r.err
            .contains("the build changes downstream/main: 0 files added, 1 removed, 0 changed"),
        "{}",
        r.err
    );
    assert!(r.err.contains("removed: hotfix.txt"), "{}", r.err);
    let head = published(&w).unwrap();
    assert_eq!(parents(&w, &head), [hotfix, build_tip(&w)]);
    assert_eq!(tree(&w, &head), tree(&w, &build_tip(&w)));
    // SC-007: the branch is debaser's again.
    upstream_moves(&mut w, &[("up.txt", "up\n")]);
    let next = run(&mut w, &["build", "--publish"]);
    assert_eq!(next.code, 0, "{}", next.all());
    assert!(!next.all().contains("did not publish"), "{}", next.all());
    assert_eq!(parents(&w, &published(&w).unwrap())[0], head);
}

#[test]
fn a_commit_pushed_after_the_start_check_is_not_covered_by_adopt() {
    let mut w = world();
    branch(&mut w, "mine", &[("mine.txt", "mine\n")]);
    seed_downstream(&w);
    push_by_hand(&w, 1, "hotfix", "hotfix by hand");
    // A step pushes another commit while the build runs.
    configure(&w, &["mine"], Extra::recipe(sneak_step(&w)));
    set_publish(&w, Some("downstream"), "main");
    let r = run(&mut w, &["build", "--adopt"]);
    assert_eq!(r.code, 1, "{}", r.all());
    assert!(
        r.out.contains(
            "not published: downstream/main has commits debaser did not publish; run debaser publish --adopt after checking them"
        ),
        "{}",
        r.out
    );
    let late = published(&w).unwrap();
    assert_eq!(git(&w, &w.clone, &["log", "-1", "--format=%s", &late]), "late push");
    assert!(install_path(&w).exists());
}

/// A step that pushes a commit to `downstream/main` while the build runs,
/// after the start check; each run's commit differs.
fn sneak_step(w: &World) -> StubRecipe {
    let bare = downstream(w).display().to_string();
    let script = format!(
        "set -e; d=$(mktemp -d); git clone -q '{bare}' \"$d\"; cd \"$d\"; echo $$ >> late.txt; git add late.txt; \
         git -c user.name=Late -c user.email=late@example.invalid commit -qm 'late push'; git push -q origin HEAD:main"
    );
    let mut recipe = stub_recipe();
    recipe.steps.push(step("sneak", &["sh", "-c", &script]));
    recipe
}

/// `--adopt` covers what the start check saw; a commit pushed later needs a
/// yes on a terminal (US2-4): no declines with exit 0, yes publishes over it.
#[test]
fn on_a_terminal_a_commit_pushed_after_the_start_check_needs_a_yes() {
    let mut w = world();
    branch(&mut w, "mine", &[("mine.txt", "mine\n")]);
    seed_downstream(&w);
    configure(&w, &["mine"], Extra::recipe(sneak_step(&w)));
    set_publish(&w, Some("downstream"), "main");
    let no = run_with(&mut w, With::answers(&["n"]), &["build", "--adopt"]);
    assert_eq!(no.code, 0, "{}", no.all());
    assert!(
        no.out.contains("replacing what debaser did not publish? [y/N]"),
        "{}",
        no.out
    );
    assert_eq!(result_doc(&w)["publication"]["outcome"], "declined");
    let late = published(&w).unwrap();
    assert_eq!(git(&w, &w.clone, &["log", "-1", "--format=%s", &late]), "late push");
    let yes = run_with(&mut w, With::answers(&["y"]), &["build", "--adopt"]);
    assert_eq!(yes.code, 0, "{}", yes.all());
    let later = git(&w, &w.clone, &["rev-parse", "refs/remotes/downstream/main^1"]);
    assert_ne!(later, late);
    assert_eq!(git(&w, &w.clone, &["log", "-1", "--format=%s", &later]), "late push");
    assert_published(&w, Some(&later), &build_tip(&w));
}

/// `debaser publish` asks the consent question on a terminal too.
#[test]
fn on_a_terminal_publish_asks_for_consent_over_a_foreign_commit() {
    let mut w = publishing();
    assert_eq!(run(&mut w, &["build", "--publish"]).code, 0);
    let hotfix = push_by_hand(&w, 1, "hotfix", "hotfix by hand");
    let no = run_with(&mut w, With::answers(&["n"]), &["publish"]);
    assert_eq!(no.code, 0, "{}", no.all());
    assert!(
        no.out.contains("replacing what debaser did not publish? [y/N]")
            && no.out.contains("not published: you declined"),
        "{}",
        no.out
    );
    assert_eq!(published(&w), Some(hotfix.clone()));
    let yes = run_with(&mut w, With::answers(&["y"]), &["publish"]);
    assert_eq!(yes.code, 0, "{}", yes.all());
    assert_published(&w, Some(&hotfix), &build_tip(&w));
}

#[test]
fn on_a_terminal_one_consent_question_publishes_on_yes_and_declines_on_no() {
    let mut w = publishing();
    assert_eq!(run(&mut w, &["build", "--publish"]).code, 0);
    let hotfix = push_by_hand(&w, 1, "hotfix", "hotfix by hand");
    let no = run_with(&mut w, With::answers(&["n"]), &["build", "--publish"]);
    assert_eq!(no.code, 0, "{}", no.all());
    let build = build_tip(&w);
    assert!(
        no.out.contains(&format!(
            "Publish {} to downstream/main, replacing what debaser did not publish? [y/N]",
            short(&build)
        )),
        "{}",
        no.out
    );
    assert!(no.out.contains("not published: you declined"), "{}", no.out);
    assert_eq!(published(&w), Some(hotfix.clone()));
    // Without --publish the consent question is the only question.
    let yes = run_with(&mut w, With::answers(&["y"]), &["build"]);
    assert_eq!(yes.code, 0, "{}", yes.all());
    assert!(
        yes.out.contains("replacing what debaser did not publish? [y/N]"),
        "{}",
        yes.out
    );
    assert!(!yes.out.contains("to downstream/main? [y/N]"), "{}", yes.out);
    assert_published(&w, Some(&hotfix), &build_tip(&w));
}

/// Below the live view, where progress lines are not printed, the consent
/// question itself lists what a yes would replace (FR-007, FR-012).
#[test]
fn below_the_live_view_the_consent_question_lists_the_commits_and_the_changes() {
    let mut w = publishing();
    assert_eq!(run(&mut w, &["build", "--publish"]).code, 0);
    let hotfix = push_by_hand(&w, 1, "hotfix", "hotfix by hand");
    let no = run_with(
        &mut w,
        With {
            answers: Some(vec!["n".into()]),
            answer_after: Some("replacing what debaser did not publish? [y/N]".into()),
            live: true,
            ..Default::default()
        },
        &["build", "--publish"],
    );
    assert_eq!(no.code, 0, "{}", no.all());
    let listed = format!(
        "downstream/main has 1 commit debaser did not publish:\n  {} hotfix by hand\n",
        short(&hotfix)
    );
    let at = no.out.find(&listed).unwrap_or_else(|| panic!("{}", no.out));
    let changes = no
        .out
        .find("the build changes downstream/main: 0 files added, 1 removed, 0 changed\n    removed: hotfix.txt\n")
        .unwrap_or_else(|| panic!("{}", no.out));
    // The last one: the terminal's notification names the question first.
    let question = no
        .out
        .rfind("replacing what debaser did not publish? [y/N]")
        .unwrap_or_else(|| panic!("{}", no.out));
    assert!(at < changes && changes < question, "{}", no.out);
    assert_eq!(published(&w), Some(hotfix));
}

/// The published head is read where the remote pushes to, so the head that
/// is checked is the one the push moves; a remote that pushes to several
/// repositories is refused.
#[test]
fn the_published_head_is_read_where_the_remote_pushes_and_several_push_urls_are_refused() {
    let mut w = publishing();
    let bare = downstream(&w).display().to_string();
    assert_eq!(run(&mut w, &["build", "--publish"]).code, 0);
    // Fetches read a mirror still at debaser's publish; someone pushed to the real branch.
    let mirror = w.root.join("mirror.git").display().to_string();
    git(&w, &w.root, &["clone", "-q", "--bare", &bare, &mirror]);
    let hotfix = push_by_hand(&w, 1, "hotfix", "hotfix by hand");
    git(&w, &w.clone, &["remote", "set-url", "downstream", &mirror]);
    git(&w, &w.clone, &["remote", "set-url", "--push", "downstream", &bare]);
    let r = run(&mut w, &["build", "--publish"]);
    assert_eq!(r.code, 1, "{}", r.all());
    assert!(
        r.err.contains("downstream/main has 1 commit debaser did not publish:")
            && r.err.contains(&format!("  {} hotfix by hand", short(&hotfix))),
        "{}",
        r.err
    );
    assert_eq!(published(&w), Some(hotfix.clone()));
    git(
        &w,
        &w.clone,
        &["remote", "set-url", "--add", "--push", "downstream", &mirror],
    );
    let r = run(&mut w, &["build", "--publish"]);
    assert_eq!(r.code, 1, "{}", r.all());
    assert!(
        r.err
            .contains("cannot fetch downstream/main: downstream pushes to 2 URLs; a publish goes to one repository"),
        "{}",
        r.err
    );
    assert_eq!(published(&w), Some(hotfix));
}

/// FR-019 with a publish remote that fetches from a mirror and pushes to the
/// real repository: `status` shows the head debaser saw where it pushes, and
/// `refs/remotes/downstream/main`, which a plain `git fetch` fills from the
/// mirror, is left to git.
#[test]
fn status_shows_the_head_where_the_remote_pushes_when_it_fetches_elsewhere() {
    let mut w = publishing();
    let bare = downstream(&w).display().to_string();
    let mirror = w.root.join("mirror.git").display().to_string();
    git(&w, &w.root, &["init", "-q", "--bare", "-b", "main", &mirror]);
    git(
        &w,
        &w.clone,
        &["push", "-q", &mirror, "refs/remotes/upstream/main:refs/heads/main"],
    );
    git(&w, &w.clone, &["remote", "set-url", "downstream", &mirror]);
    git(&w, &w.clone, &["remote", "set-url", "--push", "downstream", &bare]);
    assert_eq!(run(&mut w, &["build", "--publish"]).code, 0);
    let head = published(&w).unwrap();
    assert_eq!(tip(&w, "refs/remotes/downstream/main"), None);
    git(&w, &w.clone, &["fetch", "-q", "downstream"]);
    assert_ne!(tip(&w, "refs/remotes/downstream/main"), Some(head.clone()));
    let r = run(&mut w, &["status"]);
    let line = regex_lite::Regex::new(&format!(
        r"published {} \(\S+ ago\) · holds the last build\n",
        short(&head)
    ))
    .unwrap();
    assert!(line.is_match(&r.out), "{}", r.out);
    let doc: Value = serde_json::from_str(&run(&mut w, &["status", "--json"]).out).unwrap();
    assert_eq!(
        (&doc["publish"]["head"], &doc["publish"]["exists"]),
        (&json!(head), &json!(true)),
        "{doc}"
    );
}

/// FR-006 with FR-012: `build --adopt` keeps the head the start check saw
/// with the stopped run; `continue` publishes over it.
#[test]
fn a_stopped_adopt_run_keeps_the_head_it_saw_and_continue_publishes_over_it() {
    let mut w = world();
    branch(&mut w, "mine", &[("mine.txt", "mine\n")]);
    branch(&mut w, "bad", &[("bad.txt", "BROKEN\n")]);
    configure(&w, &["mine"], Extra::default());
    downstream(&w);
    set_publish(&w, Some("downstream"), "main");
    assert_eq!(run(&mut w, &["build", "--publish"]).code, 0);
    let hotfix = push_by_hand(&w, 1, "hotfix", "hotfix by hand");
    configure(&w, &["mine", "bad"], Extra::default());
    set_publish(&w, Some("downstream"), "main");
    let stopped = run(&mut w, &["build", "--adopt"]);
    assert_eq!(stopped.code, 3, "{}", stopped.all());
    let kept = state(&w).unwrap().publish.unwrap();
    assert!(kept.requested && kept.adopt);
    assert_eq!(
        kept.seen,
        Some(debaser::core::runstate::Seen::At { commit: hotfix.clone() })
    );
    fs::remove_file(w.clone.join("bad.txt")).unwrap();
    let fixed = run(&mut w, &["continue"]);
    assert_eq!(fixed.code, 0, "{}", fixed.all());
    assert_published(&w, Some(&hotfix), &build_tip(&w));
}

/// A commit pushed while the `build --adopt` run was stopped is not covered.
#[test]
fn a_commit_pushed_while_an_adopt_run_is_stopped_needs_consent_again() {
    let mut w = world();
    branch(&mut w, "mine", &[("mine.txt", "mine\n")]);
    branch(&mut w, "bad", &[("bad.txt", "BROKEN\n")]);
    configure(&w, &["mine"], Extra::default());
    downstream(&w);
    set_publish(&w, Some("downstream"), "main");
    assert_eq!(run(&mut w, &["build", "--publish"]).code, 0);
    push_by_hand(&w, 1, "hotfix", "hotfix by hand");
    configure(&w, &["mine", "bad"], Extra::default());
    set_publish(&w, Some("downstream"), "main");
    assert_eq!(run(&mut w, &["build", "--adopt"]).code, 3);
    let late = push_by_hand(&w, 1, "late", "pushed while stopped");
    fs::remove_file(w.clone.join("bad.txt")).unwrap();
    let r = run(&mut w, &["continue"]);
    assert_eq!(r.code, 1, "{}", r.all());
    assert_eq!(result_doc(&w)["publication"]["outcome"], "refused");
    assert_eq!(published(&w), Some(late));
    assert!(install_path(&w).exists());
}

/// The published branch can't be fetched at the end of a run that asked to
/// publish: exit 1 after the install, nothing pushed; `debaser publish` fails alike.
#[test]
fn a_publish_remote_that_fails_at_the_end_fails_the_publish_after_the_install() {
    let mut w = world();
    branch(&mut w, "mine", &[("mine.txt", "mine\n")]);
    downstream(&w);
    let nowhere = w.root.join("nowhere/missing.git").display().to_string();
    let mut recipe = stub_recipe();
    recipe
        .steps
        .push(step("cut", &["git", "remote", "set-url", "downstream", &nowhere]));
    configure(&w, &["mine"], Extra::recipe(recipe));
    set_publish(&w, Some("downstream"), "main");
    let r = run(&mut w, &["build", "--publish"]);
    assert_eq!(r.code, 1, "{}", r.all());
    assert!(install_path(&w).exists());
    assert_eq!(published(&w), None);
    let p = &result_doc(&w)["publication"];
    assert_eq!(p["outcome"], "failed", "{p}");
    assert!(
        p["reason"]
            .as_str()
            .is_some_and(|r| r.starts_with("cannot fetch downstream/main: ")),
        "{p}"
    );
    let again = run(&mut w, &["publish", "--json"]);
    assert_eq!(again.code, 1, "{}", again.all());
    let printed: Value = serde_json::from_str(&again.out).unwrap();
    assert_eq!(printed["outcome"], "failed", "{printed}");
    assert_eq!(published(&w), None);
}

#[test]
fn a_publish_commit_of_another_patch_list_counts_as_foreign() {
    let mut w = publishing();
    assert_eq!(run(&mut w, &["build", "--publish"]).code, 0);
    let other = push_by_hand(
        &w,
        1,
        "other",
        "debaser: acme/widget@1234567 with 0 patches\n\nDebaser-Build: 1234567\nDebaser-Branch: integration\nDebaser-Upstream: acme/widget",
    );
    let r = run(&mut w, &["build", "--publish"]);
    assert_eq!(r.code, 1, "{}", r.all());
    assert!(
        r.err.contains("downstream/main has 1 commit debaser did not publish:"),
        "{}",
        r.err
    );
    assert!(r.err.contains(short(&other)), "{}", r.err);
}

/// SC-003: a commit that copies a publish commit's message (and so its
/// trailers) onto other changes, as `git commit -C` or `cherry-pick -m1` make
/// one, is not debaser's own: its content is not the build its trailer names.
#[test]
fn a_commit_that_copies_a_publish_message_onto_other_changes_needs_consent() {
    let mut w = publishing();
    assert_eq!(run(&mut w, &["build", "--publish"]).code, 0);
    let publish = published(&w).unwrap();
    let bare = downstream(&w).display().to_string();
    let work = w.root.join("copied");
    git(&w, &w.root, &["clone", "-q", &bare, &work.display().to_string()]);
    write(&work, &[("copied.txt", "not in any build\n")]);
    git(&w, &work, &["add", "-A"]);
    git(
        &w,
        &work,
        &[
            "-c",
            "user.name=Someone",
            "-c",
            "user.email=someone@example.invalid",
            "commit",
            "-q",
            "-C",
            &publish,
        ],
    );
    git(&w, &work, &["push", "-q", "origin", "HEAD:main"]);
    let copied = git(&w, &work, &["rev-parse", "HEAD"]);
    assert_eq!(
        git(
            &w,
            &work,
            &["log", "-1", "--format=%(trailers:key=Debaser-Build,valueonly)", &copied]
        ),
        build_tip(&w)
    );
    let r = run(&mut w, &["build", "--publish"]);
    assert_eq!(r.code, 1, "{}", r.all());
    assert!(
        r.err
            .contains("debaser: downstream/main has 1 commit debaser did not publish:")
            && r.err.contains(&format!("  {} debaser: ", short(&copied))),
        "{}",
        r.err
    );
    assert_eq!(published(&w), Some(copied));
}

#[test]
fn foreign_changes_added_as_a_patch_are_not_listed_as_removed_or_changed() {
    let mut w = publishing();
    assert_eq!(run(&mut w, &["build", "--publish"]).code, 0);
    let hotfix = push_by_hand(&w, 1, "hotfix", "hotfix by hand");
    // The same change, carried as a patch now.
    branch(&mut w, "hotfix", &[("hotfix.txt", "by hand\n")]);
    configure(&w, &["mine", "hotfix"], Extra::default());
    set_publish(&w, Some("downstream"), "main");
    upstream_moves(&mut w, &[("up.txt", "up\n")]);
    let r = run(&mut w, &["build", "--adopt"]);
    assert_eq!(r.code, 0, "{}", r.all());
    assert!(
        r.err
            .contains("the build changes downstream/main: 1 file added, 0 removed, 0 changed"),
        "{}",
        r.err
    );
    assert!(r.err.contains("added: up.txt"), "{}", r.err);
    assert!(!r.err.contains("hotfix.txt"), "{}", r.err);
    assert_published(&w, Some(&hotfix), &build_tip(&w));
}

#[test]
fn on_a_terminal_a_foreign_head_holding_the_build_needs_neither_a_list_nor_a_question() {
    let mut w = publishing();
    assert_eq!(run(&mut w, &["build", "--publish"]).code, 0);
    push_by_hand(&w, 1, "hotfix", "hotfix by hand");
    branch(&mut w, "hotfix", &[("hotfix.txt", "by hand\n")]);
    configure(&w, &["mine", "hotfix"], Extra::default());
    set_publish(&w, Some("downstream"), "main");
    let r = run_with(&mut w, With::answers(&["y"]), &["build", "--publish"]);
    assert_eq!(r.code, 0, "{}", r.all());
    assert!(
        r.out
            .contains("downstream/main already holds this build; nothing to publish"),
        "{}",
        r.out
    );
    assert!(!r.out.contains("did not publish"), "{}", r.out);
    assert!(!r.out.contains("Publish "), "{}", r.out);
    // The commit debaser did not publish is still counted in the record.
    let p = &result_doc(&w)["publication"];
    assert_eq!((&p["outcome"], &p["foreign"]), (&json!("unchanged"), &json!(1)), "{p}");
    assert!(
        read(latest(&w).join("report.md")).contains("- Commits debaser did not publish: 1\n"),
        "{p}"
    );
}

#[test]
fn a_published_branch_that_cannot_be_fetched_stops_build_publish_before_anything_changes() {
    let mut w = publishing();
    let nowhere = w.root.join("nowhere/missing.git").display().to_string();
    git(&w, &w.clone, &["remote", "set-url", "downstream", &nowhere]);
    let r = run(&mut w, &["build", "--publish"]);
    assert_eq!(r.code, 1, "{}", r.all());
    assert!(r.err.contains("debaser: cannot fetch downstream/main: "), "{}", r.err);
    assert!(r.err.contains("nothing was changed"), "{}", r.err);
    assert!(state(&w).is_none());
    assert_eq!(tip(&w, "refs/heads/debaser"), None);
}

/// FR-013 with the default build directory (`../clone-debaser`, no `tree`
/// key yet): a refusal of the start check and a published branch that cannot
/// be fetched leave no build directory, no `tree` key, no run and no report.
#[test]
fn the_start_check_refuses_before_the_default_build_directory_is_made_or_recorded() {
    let mut w = world();
    branch(&mut w, "mine", &[("mine.txt", "mine\n")]);
    configure_tree(&w, &["mine"], Extra::default());
    seed_downstream(&w);
    set_publish(&w, Some("downstream"), "main");
    push_by_hand(&w, 1, "theirs", "their change");
    let nothing_changed = |w: &World, r: &Run| {
        assert!(!tree_of(w).exists(), "{}", r.all());
        assert!(list_json(w).get("tree").is_none(), "{}", list_json(w));
        assert!(state(w).is_none());
        assert!(!dir_of(w).join("reports").exists());
        assert_eq!(tip(w, "refs/heads/debaser"), None);
    };
    let r = run(&mut w, &["build", "--publish"]);
    assert_eq!(r.code, 1, "{}", r.all());
    assert!(
        r.err.contains(
            "debaser: debaser never published to downstream/main; it has 1 commit that upstream does not contain:"
        ),
        "{}",
        r.err
    );
    nothing_changed(&w, &r);
    let nowhere = w.root.join("nowhere/missing.git").display().to_string();
    git(&w, &w.clone, &["remote", "set-url", "downstream", &nowhere]);
    let r = run(&mut w, &["build", "--publish"]);
    assert_eq!(r.code, 1, "{}", r.all());
    assert!(
        r.err.contains("debaser: cannot fetch downstream/main: ")
            && r.err
                .contains("  nothing was changed; check the publish remote, then build again"),
        "{}",
        r.err
    );
    nothing_changed(&w, &r);
}

#[test]
fn adopt_over_a_head_debaser_published_shows_nothing_extra() {
    let mut w = publishing();
    assert_eq!(run(&mut w, &["build", "--publish"]).code, 0);
    let head = published(&w).unwrap();
    upstream_moves(&mut w, &[("up.txt", "up\n")]);
    let r = run(&mut w, &["build", "--adopt"]);
    assert_eq!(r.code, 0, "{}", r.all());
    assert!(!r.all().contains("did not publish"), "{}", r.all());
    assert!(!r.all().contains("the build changes"), "{}", r.all());
    assert_eq!(parents(&w, &published(&w).unwrap())[0], head);
}

#[test]
fn the_rebase_phase_never_rebases_or_pushes_the_published_branch_on_origin() {
    let mut w = world();
    let old = branch(&mut w, "release", &[("release.txt", "release\n")]);
    git(&w, &w.clone, &["push", "-q", "origin", "release"]);
    upstream_moves(&mut w, &[("up.txt", "up\n")]);
    configure_own(&w, &["release"], Extra::default());
    set_publish(&w, None, "release");
    let r = run(&mut w, &["build", "--push"]);
    assert_eq!(r.code, 0, "{}", r.all());
    assert!(
        r.all()
            .contains("\"release\" is the published branch; it is merged as it is"),
        "{}",
        r.all()
    );
    assert_eq!(on_fork(&w, "release"), old);
    assert_eq!(tip(&w, "refs/heads/release"), Some(old));
}

#[test]
fn an_own_branch_named_like_a_published_branch_elsewhere_is_rebased_and_pushed_as_before() {
    let mut w = world();
    let old = branch(&mut w, "release", &[("release.txt", "release\n")]);
    git(&w, &w.clone, &["push", "-q", "origin", "release"]);
    upstream_moves(&mut w, &[("up.txt", "up\n")]);
    configure_own(&w, &["release"], Extra::default());
    downstream(&w);
    set_publish(&w, Some("downstream"), "release");
    let r = run(&mut w, &["build", "--push"]);
    assert_eq!(r.code, 0, "{}", r.all());
    assert_ne!(on_fork(&w, "release"), old);
    assert!(!behind_upstream(&w, "release"));
}

/// The message of `commit`, as git prints it (trimmed).
fn message_of(w: &World, commit: &str) -> String {
    git(w, &w.clone, &["log", "-1", "--format=%B", commit])
}

#[test]
fn the_publish_commit_names_upstream_and_every_merged_patch_in_merge_order() {
    let mut w = world();
    let pr = pull_request(&mut w, "acme/widget", 1, &[("pr1.txt", "one\n")]);
    let pinned = branch(&mut w, "mine", &[("mine.txt", "1\n")]);
    git(&w, &w.clone, &["checkout", "-q", "mine"]);
    commit(&w, &w.clone, &[("mine.txt", "2\n")], "later");
    git(&w, &w.clone, &["checkout", "-q", "main"]);
    stub_gh(&mut w, vec![("acme/widget#1", gh("OPEN", "one"))]);
    configure(
        &w,
        &["#1", "mine"],
        Extra::default().patch("mine", json!({ "pin": pinned })),
    );
    downstream(&w);
    set_publish(&w, Some("downstream"), "main");
    let r = run(&mut w, &["build", "--publish"]);
    assert_eq!(r.code, 0, "{}", r.all());
    let head = published(&w).unwrap();
    let up = git(&w, &w.clone, &["rev-parse", "upstream/main"]);
    assert_eq!(
        message_of(&w, &head),
        format!(
            "debaser: acme/widget@{} with 2 patches\n\nUpstream: acme/widget main {up}\n\nPatches, in merge order:\n  1. acme/widget#1  {}\n     about #1\n  2. mine  {} (pinned)\n     about mine\n\nDebaser-Build: {}\nDebaser-Branch: debaser\nDebaser-Upstream: acme/widget",
            short(&up),
            short(&pr),
            short(&pinned),
            build_tip(&w)
        )
    );
}

#[test]
fn a_patch_upstream_already_contains_is_not_listed() {
    let mut w = world();
    branch(&mut w, "landed", &[("landed.txt", "landed\n")]);
    branch(&mut w, "mine", &[("mine.txt", "mine\n")]);
    // Upstream took the branch as it is.
    let upstream = w.upstream.display().to_string();
    git(&w, &w.clone, &["push", "-q", &upstream, "landed:refs/heads/main"]);
    configure(&w, &["landed", "mine"], Extra::default());
    downstream(&w);
    set_publish(&w, Some("downstream"), "main");
    let r = run(&mut w, &["build", "--publish"]);
    assert_eq!(r.code, 0, "{}", r.all());
    let message = message_of(&w, &published(&w).unwrap());
    assert!(message.contains(" with 1 patch\n"), "{message}");
    assert!(message.contains("  1. mine  "), "{message}");
    assert!(!message.contains("landed"), "{message}");
}

#[test]
fn a_retired_patch_leaves_the_next_publish_without_a_revert_commit() {
    let mut w = world();
    branch(&mut w, "mine", &[("mine.txt", "mine\n")]);
    branch(&mut w, "other", &[("other.txt", "other\n")]);
    configure(&w, &["mine", "other"], Extra::default());
    downstream(&w);
    set_publish(&w, Some("downstream"), "main");
    assert_eq!(run(&mut w, &["build", "--publish"]).code, 0);
    let first = published(&w).unwrap();
    assert!(message_of(&w, &first).contains("  2. other  "));
    let retired = run(&mut w, &["remove", "other", "--reason", "merged elsewhere"]);
    assert_eq!(retired.code, 0, "{}", retired.all());
    let r = run(&mut w, &["build", "--publish"]);
    assert_eq!(r.code, 0, "{}", r.all());
    let second = published(&w).unwrap();
    // One publish commit on top, no revert.
    assert_eq!(
        git(
            &w,
            &w.clone,
            &["rev-list", "--first-parent", &format!("{first}..{second}")]
        ),
        second
    );
    assert_eq!(git(&w, &w.clone, &["ls-tree", "--name-only", &second, "other.txt"]), "");
    let message = message_of(&w, &second);
    assert!(
        message.contains(" with 1 patch\n") && !message.contains("other"),
        "{message}"
    );
}

#[test]
fn blame_on_the_published_branch_reaches_the_patch_commit() {
    let mut w = world();
    let mine = branch(&mut w, "mine", &[("mine.txt", "mine\n")]);
    configure(&w, &["mine"], Extra::default());
    downstream(&w);
    set_publish(&w, Some("downstream"), "main");
    assert_eq!(run(&mut w, &["build", "--publish"]).code, 0);
    upstream_moves(&mut w, &[("up.txt", "up\n")]);
    assert_eq!(run(&mut w, &["build", "--publish"]).code, 0);
    let head = published(&w).unwrap();
    assert_eq!(parents(&w, &head).len(), 2);
    let blame = git(&w, &w.clone, &["blame", "-l", &head, "--", "mine.txt"]);
    assert!(blame.starts_with(&mine), "{blame}");
}

#[test]
fn status_and_list_show_where_the_published_branch_stands() {
    let mut w = publishing();
    let r = run(&mut w, &["status"]);
    assert_eq!(r.code, 0, "{}", r.all());
    assert!(r.out.contains("\npublish downstream/main\n"), "{}", r.out);
    assert!(
        r.out
            .contains("published: downstream/main not fetched yet; status --fetch fetches it"),
        "{}",
        r.out
    );
    let doc: Value = serde_json::from_str(&run(&mut w, &["status", "--json"]).out).unwrap();
    assert_eq!(doc["publish"]["exists"], Value::Null, "{doc}");
    let fetched = run(&mut w, &["status", "--fetch"]);
    assert!(
        fetched.out.contains("published: downstream/main does not exist yet"),
        "{}",
        fetched.out
    );
    // What the fetch found stays known: a plain status says so too (FR-019).
    let plain = run(&mut w, &["status"]);
    assert!(
        plain.out.contains("published: downstream/main does not exist yet"),
        "{}",
        plain.out
    );
    let doc: Value = serde_json::from_str(&run(&mut w, &["status", "--json"]).out).unwrap();
    assert_eq!(
        doc["publish"],
        json!({ "remote": "downstream", "branch": "main", "head": null, "headAt": null, "exists": false,
                "holdsLastBuild": false, "foreignCommits": 0, "fetched": false })
    );
    let keys: Vec<&String> = doc.as_object().unwrap().keys().collect();
    let at = |k: &str| keys.iter().position(|x| *x == k).unwrap();
    assert_eq!(at("publish"), at("upstream") + 1, "{keys:?}");
    assert_eq!(run(&mut w, &["build", "--publish"]).code, 0);
    let head = published(&w).unwrap();
    let r = run(&mut w, &["status"]);
    let line = regex_lite::Regex::new(&format!(
        r"published {} \(\S+ ago\) · holds the last build\n",
        short(&head)
    ))
    .unwrap();
    assert!(line.is_match(&r.out), "{}", r.out);
    let doc: Value = serde_json::from_str(&run(&mut w, &["status", "--json"]).out).unwrap();
    assert_eq!(doc["publish"]["head"], json!(head));
    assert_eq!(doc["publish"]["holdsLastBuild"], true);
    assert_eq!(doc["publish"]["foreignCommits"], 0);
    assert!(
        regex_lite::Regex::new(r"^\d{4}-\d\d-\d\dT\d\d:\d\d:\d\dZ$")
            .unwrap()
            .is_match(doc["publish"]["headAt"].as_str().unwrap()),
        "{doc}"
    );
    // Someone pushes by hand: the next fetch shows it.
    push_by_hand(&w, 1, "hotfix", "hotfix by hand");
    let r = run(&mut w, &["status", "--fetch"]);
    assert!(
        r.out
            .contains(" · differs from the last build · 1 commit debaser did not publish"),
        "{}",
        r.out
    );
    let doc: Value = serde_json::from_str(&run(&mut w, &["status", "--fetch", "--json"]).out).unwrap();
    assert_eq!(
        (&doc["publish"]["foreignCommits"], &doc["publish"]["fetched"]),
        (&json!(1), &json!(true))
    );
    // `list` shows the target in its header and in --json.
    let list = run(&mut w, &["list"]);
    assert!(list.out.contains("\npublish downstream/main\n"), "{}", list.out);
    let doc: Value = serde_json::from_str(&run(&mut w, &["list", "--json"]).out).unwrap();
    assert_eq!(
        doc["config"]["publish"],
        json!({ "remote": "downstream", "branch": "main" }),
        "{doc}"
    );
}

#[test]
fn a_recorded_head_whose_commit_is_gone_is_shown_as_recorded() {
    let mut w = publishing();
    assert_eq!(run(&mut w, &["build", "--publish"]).code, 0);
    // The ref that kept the head is gone, and the record names a commit this repository lacks.
    git(&w, &w.clone, &["update-ref", "-d", "refs/debaser/published_head"]);
    let gone = "1".repeat(40);
    let record = json!({ "remote": "downstream", "branch": "main", "head": gone });
    fs::write(dir_of(&w).join("published.json"), record.to_string()).unwrap();
    let r = run(&mut w, &["status"]);
    assert!(
        r.out
            .contains("\npublished 1111111 (not in this repository; status --fetch fetches it)\n"),
        "{}",
        r.out
    );
    let doc: Value = serde_json::from_str(&run(&mut w, &["status", "--json"]).out).unwrap();
    assert_eq!(
        doc["publish"],
        json!({ "remote": "downstream", "branch": "main", "head": gone, "headAt": null, "exists": true,
                "holdsLastBuild": false, "foreignCommits": 0, "fetched": false })
    );
    // The next fetch records the head again.
    let r = run(&mut w, &["status", "--fetch"]);
    assert!(r.out.contains(" · holds the last build\n"), "{}", r.out);
    assert_eq!(tip(&w, "refs/debaser/published_head"), published(&w));
}

#[test]
fn results_record_each_publication_outcome() {
    let mut w = publishing();
    // published, through --json
    let r = run(&mut w, &["build", "--publish", "--json"]);
    assert_eq!(r.code, 0, "{}", r.all());
    let printed: Value = serde_json::from_str(&r.out).unwrap();
    let head = published(&w).unwrap();
    assert_eq!(
        printed["publication"],
        json!({ "outcome": "published", "remote": "downstream", "branch": "main",
                "build": build_tip(&w), "commit": head, "foreign": 0 })
    );
    assert_eq!(printed, result_doc(&w));
    let report = read(latest(&w).join("report.md"));
    assert!(
        report.contains("## Publish\n\n- Target: downstream/main\n- Outcome: published\n"),
        "{report}"
    );
    // unchanged
    assert_eq!(run(&mut w, &["build", "--publish"]).code, 0);
    let p = &result_doc(&w)["publication"];
    assert_eq!((&p["outcome"], &p["head"]), (&json!("unchanged"), &json!(head)), "{p}");
    assert!(p.get("commit").is_none(), "{p}");
    // not requested
    assert_eq!(run(&mut w, &["build"]).code, 0);
    let p = result_doc(&w)["publication"].clone();
    assert_eq!(p["outcome"], "not-requested", "{p}");
    assert!(p["reason"].is_string(), "{p}");
    // declined
    upstream_moves(&mut w, &[("up.txt", "up\n")]);
    assert_eq!(run_with(&mut w, With::answers(&["n"]), &["build"]).code, 0);
    assert_eq!(result_doc(&w)["publication"]["outcome"], "declined");
    // failed
    protect(&downstream(&w));
    let r = run(&mut w, &["build", "--publish", "--json"]);
    assert_eq!(r.code, 1, "{}", r.all());
    let printed: Value = serde_json::from_str(&r.out).unwrap();
    assert_eq!(
        (&printed["publication"]["outcome"], &printed["exitCode"]),
        (&json!("failed"), &json!(1))
    );
    assert!(
        printed["publication"]["reason"]
            .as_str()
            .unwrap()
            .contains("main is protected"),
        "{printed}"
    );
    assert!(read(latest(&w).join("report.md")).contains("- Outcome: failed\n"));
}

#[test]
fn a_refused_publication_is_recorded_in_the_result() {
    let mut w = world();
    branch(&mut w, "mine", &[("mine.txt", "mine\n")]);
    seed_downstream(&w);
    // A step pushes another commit while the build runs.
    configure(&w, &["mine"], Extra::recipe(sneak_step(&w)));
    set_publish(&w, Some("downstream"), "main");
    assert_eq!(run(&mut w, &["build", "--adopt"]).code, 1);
    let doc = result_doc(&w);
    assert_eq!(
        (&doc["outcome"], &doc["exitCode"]),
        (&json!("failed"), &json!(1)),
        "{doc}"
    );
    assert_eq!(doc["publication"]["outcome"], "refused", "{doc}");
    assert_eq!(doc["publication"]["foreign"], 1, "{doc}");
}

#[test]
fn without_a_target_no_new_key_appears() {
    let mut w = world();
    branch(&mut w, "mine", &[("mine.txt", "mine\n")]);
    configure(&w, &["mine"], Extra::default());
    assert_eq!(run(&mut w, &["build"]).code, 0);
    assert!(result_doc(&w).get("publication").is_none());
    let status: Value = serde_json::from_str(&run(&mut w, &["status", "--json"]).out).unwrap();
    assert!(status.get("publish").is_none(), "{status}");
    let list: Value = serde_json::from_str(&run(&mut w, &["list", "--json"]).out).unwrap();
    assert!(list["config"].get("publish").is_none(), "{list}");
    assert!(!dir_of(&w).join("builds").exists());
    assert_eq!(tip(&w, "refs/debaser/last_build"), None);
    let text = run(&mut w, &["status"]).out;
    assert!(!text.contains("publish"), "{text}");
}

#[test]
fn publish_publishes_a_build_that_was_declined_and_writes_no_report() {
    let mut w = publishing();
    assert_eq!(run_with(&mut w, With::answers(&["n"]), &["build"]).code, 0);
    assert_eq!(published(&w), None);
    let report = latest_link(&w);
    let written = |w: &World| {
        (
            read(latest(w).join("result.json")),
            read(latest(w).join("report.md")),
            fs::read_dir(latest(w).parent().unwrap()).unwrap().count(),
        )
    };
    let before = written(&w);
    let r = run(&mut w, &["publish"]);
    assert_eq!(r.code, 0, "{}", r.all());
    let head = assert_published(&w, None, &build_tip(&w));
    assert!(
        r.out.contains(&format!(
            "published {} to downstream/main as {}",
            short(&build_tip(&w)),
            short(&head)
        )),
        "{}",
        r.out
    );
    assert_eq!(latest_link(&w), report);
    assert_eq!(written(&w), before);
    // Again: nothing to publish.
    let again = run(&mut w, &["publish"]);
    assert_eq!(again.code, 0, "{}", again.all());
    assert!(
        again
            .out
            .contains("downstream/main already holds this build; nothing to publish"),
        "{}",
        again.out
    );
}

#[test]
fn rollback_never_touches_the_published_branch_and_publish_publishes_the_restored_build() {
    let mut w = publishing();
    assert_eq!(run(&mut w, &["build", "--publish"]).code, 0);
    let a = build_tip(&w);
    upstream_moves(&mut w, &[("up.txt", "up\n")]);
    assert_eq!(run(&mut w, &["build", "--publish"]).code, 0);
    let b_head = published(&w).unwrap();
    let back = run(&mut w, &["rollback"]);
    assert_eq!(back.code, 0, "{}", back.all());
    assert!(
        back.out.contains(
            "  the published branch downstream/main still holds the build it had; run debaser publish to publish this one"
        ),
        "{}",
        back.out
    );
    assert_eq!(build_tip(&w), a);
    assert_eq!(published(&w), Some(b_head.clone()));
    let r = run(&mut w, &["publish"]);
    assert_eq!(r.code, 0, "{}", r.all());
    let head = published(&w).unwrap();
    assert_eq!(parents(&w, &head), [b_head, a.clone()]);
    assert_eq!(tree(&w, &head), tree(&w, &a));
}

#[test]
fn rolling_back_a_stopped_run_prints_no_publish_hint_and_publish_refuses_while_it_is_stopped() {
    let mut w = world();
    branch(&mut w, "mine", &[("mine.txt", "mine\n")]);
    branch(&mut w, "bad", &[("bad.txt", "BROKEN\n")]);
    configure(&w, &["mine", "bad"], Extra::default());
    downstream(&w);
    set_publish(&w, Some("downstream"), "main");
    assert_eq!(run(&mut w, &["build"]).code, 3);
    let refused = run(&mut w, &["publish"]);
    assert_eq!(refused.code, 1, "{}", refused.all());
    // The same refusal, with where the run stopped and what goes on, as the other commands give.
    assert!(
        refused
            .err
            .contains("a run is stopped or in progress; resume it with `continue` or undo it with `rollback`")
            && refused.err.contains("  stopped: while ")
            && refused.err.contains("  report: ")
            && refused.err.contains("  next: debaser continue, or debaser rollback"),
        "{}",
        refused.err
    );
    let back = run(&mut w, &["rollback"]);
    assert_eq!(back.code, 0, "{}", back.all());
    assert!(!back.out.contains("published branch"), "{}", back.out);
    assert_eq!(published(&w), None);
}

#[test]
fn publish_refuses_a_tip_debaser_did_not_finish() {
    let mut w = publishing();
    assert_eq!(run(&mut w, &["build"]).code, 0);
    // A commit made by hand on the integration branch (built in place: the clone is on it).
    commit(&w, &w.clone, &[("by-hand.txt", "x\n")], "by hand");
    let r = run(&mut w, &["publish"]);
    assert_eq!(r.code, 1, "{}", r.all());
    assert!(
        r.err
            .contains("only a build debaser finished can be published; build again"),
        "{}",
        r.err
    );
    assert_eq!(published(&w), None);
}

#[test]
fn a_build_finished_before_the_target_was_set_cannot_be_published() {
    let mut w = world();
    branch(&mut w, "mine", &[("mine.txt", "mine\n")]);
    configure(&w, &["mine"], Extra::default());
    assert_eq!(run(&mut w, &["build"]).code, 0);
    let without = run(&mut w, &["publish"]);
    assert_eq!(without.code, 1, "{}", without.all());
    assert!(
        without.err.contains("publish needs a publish target in "),
        "{}",
        without.err
    );
    downstream(&w);
    set_publish(&w, Some("downstream"), "main");
    let r = run(&mut w, &["publish"]);
    assert_eq!(r.code, 1, "{}", r.all());
    assert!(
        r.err
            .contains("only a build debaser finished can be published; build again"),
        "{}",
        r.err
    );
    // A rollback to that build does not suggest a publish that would refuse it (FR-018).
    upstream_moves(&mut w, &[("up.txt", "up\n")]);
    assert_eq!(run(&mut w, &["build"]).code, 0);
    let back = run(&mut w, &["rollback"]);
    assert_eq!(back.code, 0, "{}", back.all());
    assert!(
        back.out.contains(
            "  the published branch downstream/main still holds the build it had; the restored build cannot be published with debaser publish (build again to publish)"
        ),
        "{}",
        back.out
    );
    assert!(!back.out.contains("run debaser publish"), "{}", back.out);
    let r = run(&mut w, &["publish"]);
    assert_eq!(r.code, 1, "{}", r.all());
}

#[test]
fn publish_adopt_publishes_over_a_foreign_commit_and_json_prints_the_record() {
    let mut w = publishing();
    assert_eq!(run(&mut w, &["build", "--publish"]).code, 0);
    let hotfix = push_by_hand(&w, 1, "hotfix", "hotfix by hand");
    let refused = run(&mut w, &["publish", "--json"]);
    assert_eq!(refused.code, 1, "{}", refused.all());
    let printed: Value = serde_json::from_str(&refused.out).unwrap();
    assert_eq!(printed["outcome"], "refused", "{printed}");
    assert!(
        refused
            .err
            .contains("downstream/main has 1 commit debaser did not publish:"),
        "{}",
        refused.err
    );
    assert_eq!(published(&w), Some(hotfix.clone()));
    let adopted = run(&mut w, &["publish", "--adopt", "--json"]);
    assert_eq!(adopted.code, 0, "{}", adopted.all());
    let printed: Value = serde_json::from_str(&adopted.out).unwrap();
    let head = published(&w).unwrap();
    assert_eq!(
        printed,
        json!({ "outcome": "published", "remote": "downstream", "branch": "main", "build": build_tip(&w),
                "head": hotfix, "commit": head, "foreign": 1 })
    );
    assert!(adopted.err.contains("removed: hotfix.txt"), "{}", adopted.err);
    assert_eq!(assert_published(&w, Some(&hotfix), &build_tip(&w)), head);
}

/// FR-002, FR-016: the guards look where a push really goes, as the publish
/// itself does: a `pushInsteadOf` that sends pushes to downstream to the
/// upstream repository is refused before anything is fetched or pushed.
#[test]
fn a_push_url_rewritten_to_upstream_is_refused_like_a_push_url_set_there() {
    let mut w = publishing();
    assert_eq!(run(&mut w, &["build"]).code, 0);
    let before = ls_remote(&w, &w.upstream, "main");
    let rule = format!("url.{}.pushInsteadOf", w.upstream.display());
    git(&w, &w.clone, &["config", &rule, &downstream(&w).display().to_string()]);
    for args in [&["publish", "--adopt"][..], &["build", "--adopt"]] {
        let r = run(&mut w, args);
        assert_eq!(r.code, 1, "{args:?}: {}", r.all());
        assert!(
            r.err.contains(
                "publish target downstream/main is the upstream branch: downstream pushes to the upstream repository; nothing was changed"
            ),
            "{args:?}: {}",
            r.err
        );
    }
    assert_eq!(ls_remote(&w, &w.upstream, "main"), before);
    assert_eq!(published(&w), None);
}

/// FR-002, FR-016: a remote git knows from a `.git/remotes/<name>` file (no
/// `remote.<name>` configuration) pushes where that file says; the guard reads
/// the same URL git pushes to, so one that names upstream is refused.
#[test]
fn a_remote_git_resolves_from_a_remotes_file_is_checked_where_it_pushes() {
    let mut w = publishing();
    assert_eq!(run(&mut w, &["build"]).code, 0);
    let before = ls_remote(&w, &w.upstream, "main");
    let remotes = w.clone.join(".git/remotes");
    fs::create_dir_all(&remotes).unwrap();
    fs::write(remotes.join("shipping"), format!("URL: {}\n", w.upstream.display())).unwrap();
    set_publish(&w, Some("shipping"), "main");
    let r = run(&mut w, &["publish", "--adopt"]);
    assert_eq!(r.code, 1, "{}", r.all());
    assert!(
        r.err.contains(
            "publish target shipping/main is the upstream branch: shipping pushes to the upstream repository; nothing was changed"
        ),
        "{}",
        r.err
    );
    assert_eq!(ls_remote(&w, &w.upstream, "main"), before);
}

#[test]
fn publish_refuses_a_target_that_pushes_to_upstream() {
    let mut w = publishing();
    assert_eq!(run(&mut w, &["build"]).code, 0);
    let upstream = w.upstream.display().to_string();
    git(&w, &w.clone, &["remote", "set-url", "--push", "downstream", &upstream]);
    let r = run(&mut w, &["publish"]);
    assert_eq!(r.code, 1, "{}", r.all());
    assert!(r.err.contains("; nothing was changed"), "{}", r.err);
    assert!(!ls_remote(&w, &w.upstream, "main").is_empty());
    assert_eq!(published(&w), None);
}
