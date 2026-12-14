//! Port of `tests/integration/status.test.ts` (see main.rs).
//!
//! `parity:status-pr-states` and `parity:status-own-branches` cover the
//! unknown PR state and the own branch states byte for byte. The tests here
//! need a finished build's report, a lock written by hand (a live or a dead
//! holder) or a leftover rebase check marker.

use std::fs;

use regex_lite::Regex;
use serde_json::{Value, json};

use crate::common::*;

/// Whether `pattern` (multi-line mode) matches somewhere in `text`.
fn matches(text: &str, pattern: &str) -> bool {
    Regex::new(&format!("(?m){pattern}")).unwrap().is_match(text)
}

/// `status --json`, parsed.
fn status_json(w: &mut World, args: &[&str]) -> Value {
    let mut all = vec!["status", "--json"];
    all.extend_from_slice(args);
    let r = run(w, &all);
    serde_json::from_str(&r.out).unwrap_or_else(|e| panic!("{e}: {}", r.all()))
}

/// A lock file as a command of process `pid` leaves it (0.1.x's content).
fn hold_lock(w: &World, pid: u64, command: &str, started_at: &str) {
    fs::write(
        dir_of(w).join("lock"),
        json!({ "pid": pid, "command": command, "startedAt": started_at }).to_string(),
    )
    .unwrap();
}

/// A live process other than the debaser child: the test process itself.
fn live_pid() -> u64 {
    u64::from(std::process::id())
}

#[test]
fn status_reads_an_older_result_json_that_says_unverified_as_none() {
    let mut w = world();
    branch(&mut w, "plain", &[("plain.txt", "plain\n")]);
    configure(&w, &["plain"], Extra::default());
    assert_eq!(run(&mut w, &["build"]).code, 0);
    let path = latest(&w).join("result.json");
    let saved = read(&path);
    assert!(saved.contains(r#""acceptance": "none""#), "{saved}");
    fs::write(
        &path,
        saved.replace(r#""acceptance": "none""#, r#""acceptance": "unverified""#),
    )
    .unwrap();
    let text = run(&mut w, &["status"]);
    assert!(matches(&text.out, r"^plain .* pass +-$"), "{}", text.out);
    assert!(!text.out.contains("unverified"), "{}", text.out);
    assert_eq!(status_json(&mut w, &[])["patches"][0]["acceptance"], "none");
}

#[test]
fn status_reports_a_check_added_after_the_last_build_as_not_run_yet_not_as_none() {
    let mut w = world();
    branch(&mut w, "plain", &[("plain.txt", "plain\n")]);
    configure(&w, &["plain"], Extra::default());
    assert_eq!(run(&mut w, &["build"]).code, 0);
    configure(
        &w,
        &["plain"],
        Extra::default().patch("plain", json!({ "acceptance": { "run": ["true"] } })),
    );
    assert_eq!(status_json(&mut w, &[])["patches"][0]["acceptance"], Value::Null);
    let out = run(&mut w, &["status"]).out;
    assert!(matches(&out, r"^plain .* pass +-$"), "{out}");
}

#[test]
fn status_reads_origin_from_gits_own_ref_so_a_branch_force_pushed_by_hand_isnt_diverged() {
    let mut w = world();
    branch(&mut w, "mine", &[("mine.txt", "mine\n")]);
    git(&w, &w.clone, &["push", "-q", "origin", "mine"]);
    upstream_moves(&mut w, &[("up.txt", "up\n")]);
    configure_own(&w, &["mine"], Extra::default());
    // A run records origin's tip; then the branch is rebased and force-pushed by hand.
    assert_eq!(run(&mut w, &["build"]).code, 0);
    git(&w, &w.clone, &["fetch", "-q", "upstream"]);
    git(&w, &w.clone, &["checkout", "-q", "-b", "redo", "upstream/main"]);
    commit(&w, &w.clone, &[("mine.txt", "mine again\n")], "mine: change");
    git(&w, &w.clone, &["branch", "-q", "-f", "mine", "redo"]);
    git(&w, &w.clone, &["push", "-q", "-f", "origin", "mine"]);
    let out = run(&mut w, &["status"]).out;
    assert!(matches(&out, r"mine +✓ clean +✓ up to date"), "{out}");
}

#[test]
fn status_checks_an_own_prs_rebased_branch_against_upstream_not_the_pr_as_last_fetched() {
    let mut w = world();
    own_pull_request(&mut w, 5, "feature", &[("base.txt", &conflicting_line("FEATURE"))]);
    stub_gh(
        &mut w,
        vec![(
            "acme/widget#5",
            GhAnswer {
                head: Some("me/widget:feature".into()),
                ..gh("OPEN", "feature")
            },
        )],
    );
    upstream_moves(&mut w, &[("base.txt", &conflicting_line("UPSTREAM"))]);
    let h = stub_harness(&w, take_theirs());
    configure_own(&w, &["#5"], Extra::list(json!({ "harness": h.config(json!({})) })));
    // A build's copy of the PR and of upstream, from before the rebase.
    git(&w, &w.clone, &["fetch", "-q", "upstream"]);
    let upstream = w.upstream.display().to_string();
    git(
        &w,
        &w.clone,
        &[
            "fetch",
            "-q",
            &upstream,
            "refs/pull/5/head:refs/debaser/acme/widget/pull/5",
        ],
    );
    let before = run(&mut w, &["status"]).out;
    assert!(matches(&before, r"acme/widget#5 +✗ 1 conflict"), "{before}");
    let rebased = run(&mut w, &["rebase", "--push"]);
    assert_eq!(rebased.code, 0, "{}", rebased.all());
    let after = run(&mut w, &["status"]).out;
    assert!(matches(&after, r"acme/widget#5 +✓ clean +✓ up to date"), "{after}");
}

#[test]
fn status_shows_a_branch_under_an_in_worktree_rebase_check_as_rebasing_checking() {
    let mut w = world();
    branch(&mut w, "diverged", &[("diverged.txt", "1\n")]);
    git(&w, &w.clone, &["push", "-q", "origin", "diverged"]);
    git(&w, &w.clone, &["checkout", "-q", "diverged"]);
    commit(&w, &w.clone, &[("diverged.txt", "pushed\n")], "change");
    git(&w, &w.clone, &["push", "-q", "-f", "origin", "diverged"]);
    git(&w, &w.clone, &["reset", "-q", "--hard", "HEAD^"]);
    let local = commit(&w, &w.clone, &[("diverged.txt", "local\n")], "change");
    git(&w, &w.clone, &["checkout", "-q", "main"]);
    configure_own(&w, &["diverged"], Extra::default());
    assert!(run(&mut w, &["status"]).out.contains("diverged from origin"));
    git(
        &w,
        &w.clone,
        &["update-ref", "refs/debaser/rebase-checking/diverged", &local],
    );
    // Another live process (the test itself) holds the lock: the check is running.
    hold_lock(&w, live_pid(), "rebase", "2026-11-04T10:00:00Z");
    let shown = run(&mut w, &["status"]).out;
    assert!(matches(&shown, r"^diverged .*rebasing, checking"), "{shown}");
    assert!(!shown.contains("diverged from origin"), "{shown}");
    // With no rebasing command alive the marker is left over from a killed run: the divergence shows,
    // also while a command that runs no rebase check holds the lock.
    hold_lock(&w, live_pid(), "add", "2026-11-04T10:00:00Z");
    let busy = run(&mut w, &["status"]).out;
    assert!(busy.contains("diverged from origin"), "{busy}");
    assert!(!busy.contains("rebasing, checking"), "{busy}");
    fs::remove_file(dir_of(&w).join("lock")).unwrap();
    let stale = run(&mut w, &["status"]).out;
    assert!(stale.contains("diverged from origin"), "{stale}");
    assert!(!stale.contains("rebasing, checking"), "{stale}");
}

#[test]
fn status_shows_a_never_pushed_branch_under_an_in_worktree_rebase_check_as_rebasing_checking() {
    let mut w = world();
    branch(&mut w, "solo", &[("solo.txt", "solo\n")]);
    upstream_moves(&mut w, &[("upstream.txt", "moved\n")]);
    git(&w, &w.clone, &["fetch", "-q", "upstream"]);
    configure_own(&w, &["solo"], Extra::default());
    // The in-worktree rebase moved the branch onto upstream and is still running its checks.
    git(&w, &w.clone, &["rebase", "-q", "upstream/main", "solo"]);
    git(&w, &w.clone, &["checkout", "-q", "main"]);
    git(
        &w,
        &w.clone,
        &["update-ref", "refs/debaser/rebase-checking/solo", "solo"],
    );
    hold_lock(&w, live_pid(), "build", "2026-11-04T10:00:00Z");
    let shown = run(&mut w, &["status"]).out;
    assert!(matches(&shown, r"^solo .*rebasing, checking"), "{shown}");
    assert_eq!(status_json(&mut w, &[])["patches"][0]["rebase"], "checking");
    // A marker left over from a killed run: the branch reads as it is.
    fs::remove_file(dir_of(&w).join("lock")).unwrap();
    let stale = run(&mut w, &["status"]).out;
    assert!(matches(&stale, r"^solo .*✓ up to date"), "{stale}");
    assert!(!stale.contains("rebasing, checking"), "{stale}");
}

#[test]
fn status_shows_pr_states_pins_the_last_results_and_upstream_drift_as_text_and_json_changing_nothing() {
    let mut w = world();
    let mine = branch(&mut w, "mine", &[("mine.txt", "mine\n")]);
    pull_request(&mut w, "acme/widget", 3, &[("pr3.txt", "three\n")]);
    pull_request(&mut w, "acme/widget", 4, &[("pr4.txt", "four\n")]);
    stub_gh(
        &mut w,
        vec![
            ("acme/widget#3", gh("OPEN", "three")),
            ("acme/widget#4", gh("CLOSED", "four")),
        ],
    );
    configure(
        &w,
        &["mine", "#3", "#4"],
        Extra::default()
            .patch("mine", json!({ "pin": mine }))
            .patch("#3", json!({ "acceptance": { "run": ["true"] } })),
    );
    let built = run(&mut w, &["build"]);
    assert_eq!(built.code, 0, "{}", built.all());
    upstream_moves(&mut w, &[("up1.txt", "1\n")]);
    upstream_moves(&mut w, &[("up2.txt", "2\n")]);
    git(&w, &w.clone, &["fetch", "-q", "upstream"]);
    let refs_before = git(&w, &w.clone, &["for-each-ref"]);
    let status_before = git(&w, &w.clone, &["status", "--porcelain"]);
    // A held lock doesn't stop status; nothing is fetched without --fetch.
    hold_lock(&w, live_pid(), "build", "x");
    upstream_moves(&mut w, &[("up3.txt", "3\n")]);
    let text = run(&mut w, &["status"]);
    assert_eq!(text.code, 0, "{}", text.all());
    let out = &text.out;
    // The live lock holder is shown as running, with no continue or rollback hint.
    assert!(out.contains(&format!("running: build (pid {})", live_pid())), "{out}");
    assert!(!out.contains("continue"), "{out}");
    assert!(out.contains("2 upstream commits since the last build"), "{out}");
    // One table: merge state, own branch, PR and last results on one row per patch.
    assert!(
        matches(out, r"^PATCH +UPSTREAM +OWN BRANCH +PR +BEHIND +CHECKS +PATCH CHECK"),
        "{out}"
    );
    assert_eq!(out.lines().filter(|l| l.starts_with("PATCH ")).count(), 1, "{out}");
    assert!(
        matches(out, r"^mine +✓ clean +.* not a PR +2 +pass +- +pinned [0-9a-f]{7}$"),
        "{out}"
    );
    assert!(!out.contains("unverified"), "{out}");
    assert!(
        matches(out, r"^acme/widget#3 +✓ clean +.* open +2 +pass +pass"),
        "{out}"
    );
    assert!(matches(out, r"^acme/widget#4 +.* closed"), "{out}");
    let parsed = status_json(&mut w, &[]);
    assert_eq!(parsed["upstream"]["newCommitsSinceBuild"], 2);
    let rows: Vec<Value> = parsed["patches"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| json!([p["display"], p["pr"], p["merges"], p["acceptance"]]))
        .collect();
    assert_eq!(
        rows,
        [
            json!(["mine", null, true, "none"]),
            json!(["acme/widget#3", "OPEN", true, "pass"]),
            json!(["acme/widget#4", "CLOSED", true, "none"]),
        ]
    );
    assert_eq!(parsed["patches"][0]["pinned"], mine.as_str());
    assert_eq!(git(&w, &w.clone, &["for-each-ref"]), refs_before);
    assert_eq!(git(&w, &w.clone, &["status", "--porcelain"]), status_before);
    // --fetch reads the newest upstream.
    let fetched = run(&mut w, &["status", "--fetch"]).out;
    assert!(fetched.contains("3 upstream commits since the last build"), "{fetched}");
}

#[test]
fn status_keeps_the_last_builds_results_after_a_rebase_run() {
    let mut w = world();
    branch(&mut w, "mine", &[("mine.txt", "mine\n")]);
    configure_own(
        &w,
        &["mine"],
        Extra::default().patch("mine", json!({ "acceptance": { "run": ["true"] } })),
    );
    assert_eq!(run(&mut w, &["build"]).code, 0);
    upstream_moves(&mut w, &[("up1.txt", "1\n")]);
    let rebased = run(&mut w, &["rebase"]);
    assert_eq!(rebased.code, 0, "{}", rebased.all());
    let text = run(&mut w, &["status"]);
    assert_eq!(text.code, 0);
    assert!(
        matches(&text.out, r"^mine +.* not a PR +\S+ +pass +pass"),
        "{}",
        text.out
    );
}

#[test]
fn a_lock_left_by_a_process_that_is_gone_is_not_shown_as_a_running_command() {
    let mut w = world();
    configure(&w, &["#1"], Extra::default());
    pull_request(&mut w, "acme/widget", 1, &[("one.txt", "1\n")]);
    assert_eq!(run(&mut w, &["build"]).code, 0);
    hold_lock(&w, (1 << 22) + 12345, "build", "x");
    let shown = run(&mut w, &["status"]).out;
    assert!(shown.contains("no run in progress"), "{shown}");
    assert!(!shown.contains("running:"), "{shown}");
    assert_eq!(status_json(&mut w, &[])["running"], Value::Null);
}

#[test]
fn status_from_a_subdirectory_shows_what_it_shows_from_the_top_level() {
    let mut w = world();
    pull_request(&mut w, "acme/widget", 1, &[("base.txt", &conflicting_line("ONE"))]);
    pull_request(&mut w, "acme/widget", 2, &[("base.txt", &conflicting_line("TWO"))]);
    stub_gh(
        &mut w,
        vec![
            ("acme/widget#1", gh("OPEN", "one")),
            ("acme/widget#2", gh("OPEN", "two")),
        ],
    );
    upstream_moves(&mut w, &[("base.txt", &conflicting_line("UPSTREAM"))]);
    configure(&w, &["#1", "#2"], Extra::default());
    git(&w, &w.clone, &["fetch", "-q", "upstream"]);
    let upstream = w.upstream.display().to_string();
    for n in [1, 2] {
        let refspec = format!("refs/pull/{n}/head:refs/debaser/acme/widget/pull/{n}");
        git(&w, &w.clone, &["fetch", "-q", &upstream, &refspec]);
    }
    let sub = w.clone.join("sub/dir");
    std::fs::create_dir_all(&sub).unwrap();
    // Both PRs are checked in one batch (git 2.40 and newer), from the subdirectory too.
    let top = run(&mut w, &["status"]);
    let at_sub = With::cwd(&w, &sub);
    let inside = run_with(&mut w, at_sub, &["status"]);
    assert_eq!((top.code, inside.code), (0, 0), "{}\n{}", top.all(), inside.all());
    assert_eq!(inside.out, top.out);
    assert!(matches(&top.out, r"^acme/widget#1 +✗ 1 conflict"), "{}", top.out);
    let json = |w: &mut World, with: With| -> Value {
        let r = run_with(w, with, &["status", "--json"]);
        assert_eq!(r.code, 0, "{}", r.all());
        serde_json::from_str(&r.out).unwrap()
    };
    let from_top = json(&mut w, With::default());
    let at_sub = With::cwd(&w, &sub);
    let from_sub = json(&mut w, at_sub);
    assert_eq!(from_sub, from_top);
    assert_eq!(from_top["patches"][0]["conflicts"], json!(["base.txt"]));
}

// --- spec 013, US6: what waits for a push, and the agent fixes ------------

use crate::push::{after_held_build, after_refused_build, code, has, lacks, short, tip_of};

/// FR-021: after a refused `build --push`, a terminal's `status` counts what
/// waits in one line with one command; `--verbose` and plain output name
/// each branch with `debaser push <b>`; `status --json` ends with
/// `unpushedBuild`.
#[test]
fn status_counts_what_waits_for_a_push_on_a_terminal_and_names_each_otherwise() {
    let mut w = after_refused_build();
    let pty = run_with(&mut w, With::live(), &["status"]);
    code(&pty, 0);
    let out = unpainted(&pty.out).replace('\r', "");
    has(
        &out,
        "\n1 rebased branch and the build branch wait for a push: debaser push\n",
    );
    lacks(&out, "git push");
    lacks(&out, "was rebased earlier");
    for r in [
        run_with(&mut w, With::live(), &["status", "--verbose"]),
        run(&mut w, &["status"]),
    ] {
        code(&r, 0);
        let out = unpainted(&r.out).replace('\r', "");
        has(&out, "\ntwo was rebased earlier; push it with: debaser push two\n");
        has(
            &out,
            "\nthe build branch debaser was not pushed by the last build; push it with: debaser push debaser\n",
        );
        lacks(&out, "wait for a push");
        lacks(&out, "git push");
    }
    let doc = status_json(&mut w, &[]);
    assert_eq!(
        doc["unpushedBuild"],
        json!({ "branch": "debaser", "commit": tip_of(&w, "debaser") })
    );
    assert_eq!(
        doc.as_object().unwrap().keys().next_back().map(String::as_str),
        Some("unpushedBuild")
    );
    let two = doc["patches"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["display"] == "two")
        .unwrap()
        .clone();
    assert_eq!(two["rebaseDetail"]["kind"], json!("pending"));
    assert!(two["rebaseDetail"].get("fixes").is_none(), "{two}");
}

/// FR-021a: a branch held for its agent fixes is named with its `git show`
/// line in the short view and its block in the verbose one; `status --json`
/// has `fixes` and `fixesAccepted: false`, and no `unpushedBuild`.
#[test]
fn status_names_a_held_branchs_fixes_and_how_to_reject_them() {
    let (mut w, _) = after_held_build();
    let id = short(&w, "mine");
    let pty = run_with(&mut w, With::live(), &["status"]);
    code(&pty, 0);
    let out = unpainted(&pty.out).replace('\r', "");
    has(
        &out,
        &format!(
            "\n1 rebased branch has agent fixes to review before it is pushed:\n  mine: git show {id}\n  accept and push: debaser push mine\n  status --verbose shows how to reject them\n"
        ),
    );
    has(&out, "! rebased, fixes to review");
    let verbose = run(&mut w, &["status"]);
    code(&verbose, 0);
    has(
        &verbose.out,
        &format!(
            "\n  agent fixes to review:\n    mine: not pushed until you accept the agent's fixes\n      look at them:\n        git show {id}\n      accept them and push:\n        debaser push mine\n      reject them and keep the rebase:\n        git branch -f mine {}\n",
            short(&w, "mine~1")
        ),
    );
    lacks(&verbose.out, "mine was rebased earlier");
    let doc = status_json(&mut w, &[]);
    let mine = doc["patches"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["display"] == "mine")
        .unwrap()
        .clone();
    assert_eq!(mine["rebaseDetail"]["fixes"], json!([tip_of(&w, "mine")]));
    assert_eq!(mine["rebaseDetail"]["fixesAccepted"], json!(false));
    assert!(doc.get("unpushedBuild").is_none());
    // An unreadable record: a warning, no fixes, no error.
    fs::write(dir_of(&w).join("fixes.json"), "{ nope").unwrap();
    let warned = run(&mut w, &["status"]);
    code(&warned, 0);
    has(&warned.err, "warning: cannot read ");
    has(&warned.err, "fixes.json: ");
    lacks(&warned.out, "agent fixes to review");
    has(
        &warned.out,
        "mine was rebased earlier; push it with: debaser push mine\n",
    );
}

/// FR-021a in every view: a held branch is named with its fixes in the
/// table, the hints and `--json` when it is behind upstream again, and
/// when the patch list turns rebasing off.
#[test]
fn status_names_a_held_branch_behind_upstream_again_or_with_rebasing_off() {
    let (mut w, _) = after_held_build();
    let fix = tip_of(&w, "mine");
    upstream_moves(&mut w, &[("up2.txt", "up\n")]);
    git(&w, &w.clone, &["fetch", "-q", "upstream"]);
    let check = |w: &mut World| {
        let doc = status_json(w, &[]);
        let mine = doc["patches"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["display"] == "mine")
            .unwrap()
            .clone();
        assert_eq!(mine["rebaseDetail"]["kind"], json!("pending"), "{mine}");
        assert_eq!(mine["rebaseDetail"]["fixes"], json!([fix]), "{mine}");
        let out = run(w, &["status"]).out;
        has(&out, "! rebased, fixes to review");
        has(
            &out,
            "  agent fixes to review:\n    mine: not pushed until you accept the agent's fixes\n",
        );
    };
    check(&mut w);
    configure_own(
        &w,
        &["mine", "other"],
        Extra {
            list: json!({ "rebase": "off" }),
            ..Extra::default()
        },
    );
    check(&mut w);
}
