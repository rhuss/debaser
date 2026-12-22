//! Port of `tests/integration/propose-merged.test.ts` (spec 010, ported from
//! spec 004's suite): the plain `move --propose` asks `gh` about every
//! unpinned upstream PR, applies `build`'s merged rule to the last fetched
//! upstream, and falls back per PR with one note when it cannot ask.
//! Stories 1 and 2 of the spec, scenarios 1.1 to 1.5 and 2.1 to 2.4.

use std::fs;

use debaser::core::patchlist::{self, Source};
use regex_lite::Regex;
use serde_json::{Value, json};

use crate::common::*;

/// Whether `pattern` (multi-line mode) matches somewhere in `text`.
fn matches(text: &str, pattern: &str) -> bool {
    Regex::new(&format!("(?m){pattern}")).unwrap().is_match(text)
}

/// How often `needle` occurs in `text`.
fn count(text: &str, needle: &str) -> usize {
    text.matches(needle).count()
}

fn load(w: &World) -> debaser::core::patchlist::PatchList {
    patchlist::load(&dir_of(w)).unwrap().expect("a patch list")
}

/// An answer of the fake `gh` saying the PR is merged into `merge_commit`.
fn merged(merge_commit: &str) -> GhAnswer {
    GhAnswer {
        merge_commit: Some(merge_commit.into()),
        ..gh("MERGED", "merged upstream")
    }
}

/// A commit on the seed's main, pushed as upstream's main.
fn upstream_commit(w: &World, f: Files, message: &str) -> String {
    let sha = commit(w, &w.seed, f, message);
    git(
        w,
        &w.seed,
        &["push", "-q", &w.upstream.display().to_string(), "HEAD:main"],
    );
    sha
}

/// Writes the newest build report (v2 envelope, the shape `result_keys` in
/// src/report/report.rs reads) marking exactly `display` `skipped-merged`;
/// `tip`, when given, is the upstream base it records having run on.
fn report_marks_merged(w: &World, display: &str, source: &Value, tip: Option<&str>) {
    let stamp = dir_of(w).join("reports/20261201-100000");
    fs::create_dir_all(&stamp).unwrap();
    let mut result = json!({
        "command": "build",
        "outcome": "success",
        "patches": [
            { "source": source, "display": display, "state": "skipped-merged" },
            null,
            { "state": "merged" }
        ],
    });
    if let Some(tip) = tip {
        result["upstream"] = json!({ "ref": "refs/debaser/upstream_pin", "tip": tip });
    }
    fs::write(
        stamp.join("result.json"),
        json!({ "version": 2, "result": result }).to_string(),
    )
    .unwrap();
}

/// Scenario 1.1 and 1.2: a squash-merged PR is skipped the same way by both
/// proposal paths on the same fetched state (FR-002, FR-010, SC-001).
#[test]
fn plain_and_fetching_proposals_skip_the_same_squash_merged_pr() {
    let mut w = world();
    pull_request(&mut w, UPSTREAM_REPO, 170, &[("pr170.txt", "170\n")]);
    pull_request(&mut w, UPSTREAM_REPO, 171, &[("other.txt", "other\n")]);
    // A squash merge: upstream got the same content as a new commit, the PR's
    // own commit stays outside. Only gh's answer can tell it is merged.
    let squash = upstream_commit(&w, &[("pr170.txt", "170\n")], "squash: #170");
    stub_gh(
        &mut w,
        vec![
            ("acme/widget#170", merged(&squash)),
            ("acme/widget#171", gh("OPEN", "still open")),
        ],
    );
    configure(&w, &["#170", "#171"], Extra::default());
    let fetched = run(&mut w, &["move", "--propose", "--fetch"]);
    assert_eq!(fetched.code, 0, "{}", fetched.all());
    let plain_run = run(&mut w, &["move", "--propose"]);
    assert_eq!(plain_run.code, 0, "{}", plain_run.all());
    let out = &plain_run.out;
    // 1.1: skipped (merged upstream by state alone), no note line.
    assert!(
        matches(
            out,
            r"skipped \(in upstream already; they keep their place\):\n +acme/widget#170$"
        ),
        "{out}"
    );
    assert!(!out.contains("note: PR state"), "{out}");
    // 1.2: both runs propose the same thing for the same fetched state.
    assert_eq!(out, &fetched.out, "the fetched and plain runs differ");
}

/// Scenario 1.3: a PR merged on GitHub after the last fetch takes part, with
/// the same note `--fetch` prints for it; also when the merge commit is not
/// even in the local repository.
#[test]
fn a_pr_merged_after_the_last_fetch_takes_part_with_the_merged_note() {
    let mut w = world();
    pull_request(&mut w, UPSTREAM_REPO, 179, &[("plain.txt", "plain\n")]);
    pull_request(&mut w, UPSTREAM_REPO, 180, &[("pr180.txt", "180\n")]);
    stub_gh(&mut w, vec![("acme/widget#179", gh("OPEN", "open"))]);
    configure(&w, &["#179", "#180"], Extra::default());
    assert_eq!(run(&mut w, &["move", "--propose", "--fetch"]).code, 0);
    // Merged on GitHub only now: the squash commit is not in the last fetch.
    let squash = upstream_commit(&w, &[("pr180.txt", "180\n")], "squash: #180");
    stub_gh(
        &mut w,
        vec![
            ("acme/widget#179", gh("OPEN", "open")),
            ("acme/widget#180", merged(&squash)),
        ],
    );
    let merged_late = run(&mut w, &["move", "--propose"]);
    assert_eq!(merged_late.code, 0, "{}", merged_late.all());
    assert!(
        !merged_late.out.contains("skipped (in upstream already"),
        "{}",
        merged_late.out
    );
    assert!(
        merged_late
            .err
            .contains("debaser: note: acme/widget#180: the PR is merged, but not into the fetched main; merging it"),
        "{}",
        merged_late.all()
    );
    // A merge commit the local repository does not even have behaves the same.
    let mut v = world();
    pull_request(&mut v, UPSTREAM_REPO, 181, &[("plain.txt", "plain\n")]);
    pull_request(&mut v, UPSTREAM_REPO, 182, &[("pr182.txt", "182\n")]);
    stub_gh(
        &mut v,
        vec![
            ("acme/widget#181", gh("OPEN", "open")),
            ("acme/widget#182", merged("0123456789abcdef0123456789abcdef01234567")),
        ],
    );
    configure(&v, &["#181", "#182"], Extra::default());
    let fetched = run(&mut v, &["move", "--propose", "--fetch"]);
    assert_eq!(fetched.code, 0, "{}", fetched.all());
    // Both paths explain the test-merge of a merge commit they do not have
    // with the same stderr line (the spec's "explain it the same way" edge).
    assert!(
        fetched
            .err
            .contains("debaser: note: acme/widget#182: the PR is merged, but not into the fetched main; merging it"),
        "{}",
        fetched.all()
    );
    let absent = run(&mut v, &["move", "--propose"]);
    assert_eq!(absent.code, 0, "{}", absent.all());
    assert!(!absent.out.contains("skipped (in upstream already"), "{}", absent.out);
    assert!(
        absent
            .err
            .contains("debaser: note: acme/widget#182: the PR is merged, but not into the fetched main; merging it"),
        "{}",
        absent.all()
    );
}

/// Scenario 1.4: an open or a closed PR takes part as today, skipped only
/// when its commit is contained in upstream.
#[test]
fn open_and_closed_answers_leave_the_prs_taking_part() {
    let mut w = world();
    pull_request(&mut w, UPSTREAM_REPO, 182, &[("open.txt", "open\n")]);
    pull_request(&mut w, UPSTREAM_REPO, 183, &[("closed.txt", "closed\n")]);
    let contained = pull_request(&mut w, UPSTREAM_REPO, 184, &[("done.txt", "done\n")]);
    // The contained PR's own commit went into upstream: containment skips it.
    git(
        &w,
        &w.seed,
        &[
            "push",
            "-q",
            &w.upstream.display().to_string(),
            &format!("{contained}:refs/heads/main"),
        ],
    );
    stub_gh(
        &mut w,
        vec![
            ("acme/widget#182", gh("OPEN", "open")),
            ("acme/widget#183", gh("CLOSED", "closed")),
            ("acme/widget#184", gh("OPEN", "open")),
        ],
    );
    configure(&w, &["#182", "#183", "#184"], Extra::default());
    assert_eq!(run(&mut w, &["move", "--propose", "--fetch"]).code, 0);
    let r = run(&mut w, &["move", "--propose"]);
    assert_eq!(r.code, 0, "{}", r.all());
    assert!(
        matches(
            &r.out,
            r"skipped \(in upstream already; they keep their place\):\n +acme/widget#184$"
        ),
        "{}",
        r.out
    );
    assert!(r.out.contains("acme/widget#182"), "takes part: {}", r.out);
    assert!(r.out.contains("acme/widget#183"), "takes part: {}", r.out);
    assert!(!r.out.contains("note: PR state"), "{}", r.out);
}

/// Scenario 1.5: a pinned PR is never looked up, and only upstream containing
/// the pinned commit skips it (FR-004).
#[test]
fn a_pinned_pr_is_never_looked_up_and_skips_only_on_the_pin() {
    let mut w = world();
    let head = pull_request(&mut w, UPSTREAM_REPO, 185, &[("pr185.txt", "185\n")]);
    branch(&mut w, "side", &[("side.txt", "side\n")]);
    // The pinned commit itself went into upstream: containment skips it.
    git(
        &w,
        &w.seed,
        &[
            "push",
            "-q",
            &w.upstream.display().to_string(),
            &format!("{head}:refs/heads/main"),
        ],
    );
    stub_gh(
        &mut w,
        vec![("acme/widget#185", merged("0123456789abcdef0123456789abcdef01234567"))],
    );
    configure(&w, &["#185", "side"], Extra::default());
    let r = run(&mut w, &["move", "--propose", "--fetch"]);
    assert_eq!(r.code, 0, "{}", r.all());
    let mut list = load(&w);
    list.patches[0].pin = Some(head);
    patchlist::save(&dir_of(&w), &list).unwrap();
    gh_calls(&w); // the fetch's calls, before the pinned run
    let pinned = run(&mut w, &["move", "--propose"]);
    assert_eq!(pinned.code, 0, "{}", pinned.all());
    assert!(
        matches(
            &pinned.out,
            r"skipped \(in upstream already; they keep their place\):\n +acme/widget#185$"
        ),
        "{}",
        pinned.out
    );
    assert!(
        gh_calls(&w).is_empty(),
        "the pinned PR is asked anyway: {:?}",
        gh_calls(&w)
    );
}

/// Scenario 2.1: with no `gh` at all the proposal still runs, on the newest
/// build report, with one note; also applied with `--yes` (FR-005, FR-006).
#[test]
fn no_gh_at_all_falls_back_to_the_build_report_with_one_note() {
    let mut w = world();
    pull_request(&mut w, UPSTREAM_REPO, 190, &[("pr190.txt", "190\n")]);
    pull_request(&mut w, UPSTREAM_REPO, 191, &[("other.txt", "other\n")]);
    stub_gh(
        &mut w,
        vec![
            ("acme/widget#190", gh("OPEN", "was open then")),
            ("acme/widget#191", gh("OPEN", "open")),
        ],
    );
    configure(&w, &["#190", "#191"], Extra::default());
    assert_eq!(run(&mut w, &["move", "--propose", "--fetch"]).code, 0);
    // A squash merge the build ran into: only the report knows it now.
    upstream_commit(&w, &[("pr190.txt", "190\n")], "squash: #190");
    let source = json!(Source::Pr {
        repo: UPSTREAM_REPO.into(),
        number: 190,
    });
    report_marks_merged(&w, "acme/widget#190", &source, None);
    let was = load(&w);
    gh_missing(&mut w);
    let note =
        "note: PR states unavailable (gh: not installed); a PR squash-merged since the last build may be test-merged";
    let r = run(&mut w, &["move", "--propose"]);
    assert_eq!(r.code, 0, "{}", r.all());
    assert!(r.out.starts_with(&format!("{note}\n")), "{}", r.out);
    assert_eq!(count(&r.out, "note: PR states unavailable"), 1, "{}", r.out);
    assert!(
        matches(
            &r.out,
            r"skipped \(in upstream already; they keep their place\):\n +acme/widget#190$"
        ),
        "{}",
        r.out
    );
    // The note also leads the one-patch proposal applied with --yes (the
    // current order is kept as already best).
    let applied = run(&mut w, &["move", "--propose", "--yes"]);
    assert_eq!(applied.code, 0, "{}", applied.all());
    assert!(applied.out.starts_with(&format!("{note}\n")), "{}", applied.out);
    assert_eq!(count(&applied.out, "note: PR states unavailable"), 1, "{}", applied.out);
    assert_eq!(load(&w).patches, was.patches, "--yes kept the already best order");
}

/// The spec's first edge case: a PR on another repository is never "merged
/// upstream" by state, and the plain path never looks it up.
#[test]
fn a_pr_on_another_repository_is_never_looked_up() {
    let mut w = world();
    pull_request(&mut w, "other/tool", 5, &[("five.txt", "five\n")]);
    pull_request(&mut w, UPSTREAM_REPO, 171, &[("other.txt", "other\n")]);
    // A tempting answer: merged, with a merge commit in the fetched upstream.
    let tip = upstream_commit(&w, &[("decoy.txt", "decoy\n")], "upstream moves on");
    stub_gh(
        &mut w,
        vec![("other/tool#5", merged(&tip)), ("acme/widget#171", gh("OPEN", "open"))],
    );
    configure(&w, &["other/tool#5", "#171"], Extra::default());
    assert_eq!(run(&mut w, &["move", "--propose", "--fetch"]).code, 0);
    gh_calls(&w); // the fetch's calls, before the plain run
    let r = run(&mut w, &["move", "--propose"]);
    assert_eq!(r.code, 0, "{}", r.all());
    assert!(!r.out.contains("skipped (in upstream already"), "{}", r.out);
    assert!(!r.out.contains("note:"), "{}", r.out);
    assert_eq!(
        gh_calls(&w),
        vec!["acme/widget#171".to_string()],
        "the foreign PR is never asked"
    );
}

/// FR-007's edge case end to end: a `gh` that goes away after an answer keeps
/// that answer; only the remaining PRs fall back, and one note says so.
#[test]
fn a_gh_that_goes_away_partway_keeps_the_answer_it_gave() {
    let mut w = world();
    for n in [210, 211, 212] {
        pull_request(&mut w, UPSTREAM_REPO, n, &[(&format!("pr{n}.txt"), &format!("{n}\n"))]);
    }
    let squash = upstream_commit(&w, &[("pr210.txt", "210\n")], "squash: #210");
    stub_gh(
        &mut w,
        vec![
            ("acme/widget#210", merged(&squash)),
            ("acme/widget#211", gh("OPEN", "open")),
            ("acme/widget#212", gh("OPEN", "open")),
        ],
    );
    configure(&w, &["#210", "#211", "#212"], Extra::default());
    assert_eq!(run(&mut w, &["move", "--propose", "--fetch"]).code, 0);
    gh_calls(&w); // the fetch's calls, before the plain run
    gh_gone_after_first(&mut w);
    let r = run(&mut w, &["move", "--propose"]);
    assert_eq!(r.code, 0, "{}", r.all());
    // The answer given before gh went away still skips by the merged rule.
    assert!(
        matches(
            &r.out,
            r"skipped \(in upstream already; they keep their place\):\n +acme/widget#210$"
        ),
        "{}",
        r.out
    );
    assert!(
        r.out.starts_with(
            "note: PR states unavailable (gh: not logged in); a PR squash-merged since the last build may be test-merged\n"
        ),
        "{}",
        r.out
    );
    assert_eq!(count(&r.out, "note: PR states unavailable"), 1, "{}", r.out);
    // The first was answered, the second call failed, the third was never asked.
    assert_eq!(
        gh_calls(&w),
        vec!["acme/widget#210".to_string(), "acme/widget#211".to_string()]
    );
    assert!(
        r.out.contains("acme/widget#211"),
        "falls back and takes part: {}",
        r.out
    );
    assert!(
        r.out.contains("acme/widget#212"),
        "falls back and takes part: {}",
        r.out
    );
}

/// FR-001's "once per PR per run": a list spelling the same PR twice asks once.
#[test]
fn one_pr_spelled_twice_is_looked_up_once() {
    let mut w = world();
    pull_request(&mut w, UPSTREAM_REPO, 220, &[("pr220.txt", "220\n")]);
    pull_request(&mut w, UPSTREAM_REPO, 221, &[("plain.txt", "plain\n")]);
    stub_gh(
        &mut w,
        vec![
            ("acme/widget#220", gh("OPEN", "open")),
            ("acme/widget#221", gh("OPEN", "open")),
        ],
    );
    configure(&w, &["#220", "#220", "#221"], Extra::default());
    assert_eq!(run(&mut w, &["move", "--propose", "--fetch"]).code, 0);
    gh_calls(&w); // the fetch's calls, before the plain run
    let r = run(&mut w, &["move", "--propose"]);
    assert_eq!(r.code, 0, "{}", r.all());
    assert_eq!(
        gh_calls(&w),
        vec!["acme/widget#220".to_string(), "acme/widget#221".to_string()]
    );
    assert!(!r.out.contains("note:"), "{}", r.out);
}

/// The spec's "answered, MERGED, but no merge commit" edge: not merged by
/// state, so the report mark is not used (FR-002) and the stderr note for the
/// test-merge appears, exactly as `--fetch` prints it.
#[test]
fn a_merged_answer_without_a_merge_commit_takes_part_with_the_note() {
    let mut w = world();
    pull_request(&mut w, UPSTREAM_REPO, 230, &[("pr230.txt", "230\n")]);
    pull_request(&mut w, UPSTREAM_REPO, 231, &[("plain.txt", "plain\n")]);
    stub_gh(
        &mut w,
        vec![
            ("acme/widget#230", gh("MERGED", "merged, no merge commit")),
            ("acme/widget#231", gh("OPEN", "open")),
        ],
    );
    configure(&w, &["#230", "#231"], Extra::default());
    assert_eq!(run(&mut w, &["move", "--propose", "--fetch"]).code, 0);
    let source = json!(Source::Pr {
        repo: UPSTREAM_REPO.into(),
        number: 230,
    });
    report_marks_merged(&w, "acme/widget#230", &source, None);
    let r = run(&mut w, &["move", "--propose"]);
    assert_eq!(r.code, 0, "{}", r.all());
    assert!(!r.out.contains("skipped (in upstream already"), "{}", r.out);
    assert!(r.out.contains("acme/widget#230"), "takes part: {}", r.out);
    assert!(
        r.err
            .contains("debaser: note: acme/widget#230: the PR is merged, but not into the fetched main; merging it"),
        "{}",
        r.err
    );
    assert!(!r.out.contains("note: PR state"), "both lookups answered: {}", r.out);
}

/// Scenario 2.2: a `gh` that is not logged in is asked exactly once; the note
/// names the reason and the rest falls back (FR-007, SC-002).
#[test]
fn a_not_logged_in_gh_is_asked_once() {
    let mut w = world();
    for n in [204, 205, 206] {
        pull_request(&mut w, UPSTREAM_REPO, n, &[(&format!("pr{n}.txt"), &format!("{n}\n"))]);
    }
    stub_gh(&mut w, vec![]);
    configure(&w, &["#204", "#205", "#206"], Extra::default());
    assert_eq!(run(&mut w, &["move", "--propose", "--fetch"]).code, 0);
    gh_calls(&w); // the fetch's calls, before the plain run
    gh_not_logged_in(&mut w);
    let r = run(&mut w, &["move", "--propose"]);
    assert_eq!(r.code, 0, "{}", r.all());
    assert!(
        r.out.starts_with(
            "note: PR states unavailable (gh: not logged in); a PR squash-merged since the last build may be test-merged\n"
        ),
        "{}",
        r.out
    );
    assert_eq!(count(&r.out, "note: PR states unavailable"), 1, "{}", r.out);
    assert_eq!(
        gh_calls(&w),
        vec!["acme/widget#204".to_string()],
        "gh is asked once only"
    );
}

/// Scenario 2.3: a PR that cannot be read falls back alone; the answered PRs
/// keep the merged rule, and the note names the unreadable PR.
#[test]
fn an_unreadable_pr_keeps_the_fallback_while_answered_prs_use_the_merged_rule() {
    let mut w = world();
    pull_request(&mut w, UPSTREAM_REPO, 195, &[("pr195.txt", "195\n")]);
    pull_request(&mut w, UPSTREAM_REPO, 196, &[("other.txt", "other\n")]);
    pull_request(&mut w, UPSTREAM_REPO, 197, &[("third.txt", "third\n")]);
    let squash = upstream_commit(&w, &[("pr195.txt", "195\n")], "squash: #195");
    stub_gh(
        &mut w,
        vec![
            ("acme/widget#195", merged(&squash)),
            ("acme/widget#196", gh("OPEN", "open")),
        ],
    );
    configure(&w, &["#195", "#196", "#197"], Extra::default());
    assert_eq!(run(&mut w, &["move", "--propose", "--fetch"]).code, 0);
    gh_calls(&w); // the fetch's calls, before the plain run
    let r = run(&mut w, &["move", "--propose"]);
    assert_eq!(r.code, 0, "{}", r.all());
    assert!(
        r.out
            .starts_with("note: PR state unavailable for acme/widget#197; using the last build report\n"),
        "{}",
        r.out
    );
    assert_eq!(count(&r.out, "note:"), 1, "{}", r.out);
    // The answered PR is skipped by the merged rule; asking went on after the
    // unreadable one.
    assert!(
        matches(
            &r.out,
            r"skipped \(in upstream already; they keep their place\):\n +acme/widget#195$"
        ),
        "{}",
        r.out
    );
    assert_eq!(
        gh_calls(&w),
        vec![
            "acme/widget#195".to_string(),
            "acme/widget#196".to_string(),
            "acme/widget#197".to_string(),
        ]
    );
}

/// Scenario 2.4: without an upstream PR there is no lookup and no note (FR-008).
#[test]
fn no_pr_no_gh_call_no_note() {
    let mut w = world();
    branch(&mut w, "one", &[("one.txt", "one\n")]);
    branch(&mut w, "two", &[("two.txt", "two\n")]);
    configure(&w, &["one", "two"], Extra::default());
    let r = run(&mut w, &["move", "--propose"]);
    assert_eq!(r.code, 0, "{}", r.all());
    assert!(!r.out.contains("note:"), "{}", r.out);
    assert!(
        gh_calls(&w).is_empty(),
        "gh is asked without an upstream PR: {:?}",
        gh_calls(&w)
    );
}

/// FR-008 after `pin --clear`: a report of a build under a pin counts only
/// where the effective base contains its recorded one, so its
/// `skipped-merged` marks stop skipping a PR that `main` still needs; once
/// the release is merged into `main`, the same report counts again.
#[test]
fn a_pinned_builds_report_stops_counting_after_the_pin_is_cleared() {
    let mut w = world();
    let head = pull_request(&mut w, UPSTREAM_REPO, 240, &[("pr240.txt", "240\n")]);
    pull_request(&mut w, UPSTREAM_REPO, 241, &[("other.txt", "other\n")]);
    // A release branch with the PR's content squashed into it, tagged `v9.0.0`.
    git(&w, &w.seed, &["checkout", "-q", "-b", "rel"]);
    let squash = commit(&w, &w.seed, &[("pr240.txt", "240\n")], "squash: #240");
    git(&w, &w.seed, &["checkout", "-q", "main"]);
    tag(&w, "v9.0.0", &squash);
    configure(&w, &["#240", "#241"], Extra::default());
    assert_eq!(run(&mut w, &["pin", "v9.0.0"]).code, 0);
    no_gh(&mut w);
    assert_eq!(run(&mut w, &["move", "--propose", "--fetch"]).code, 0);
    // A build on the pin found the PR merged: the report says so, and while
    // the list is pinned its marks count.
    let source = json!(Source::Pr {
        repo: UPSTREAM_REPO.into(),
        number: 240,
    });
    report_marks_merged(&w, "acme/widget#240", &source, Some(&squash));
    let pinned = run(&mut w, &["move", "--propose"]);
    assert_eq!(pinned.code, 0, "{}", pinned.all());
    assert!(
        matches(
            &pinned.out,
            r"skipped \(in upstream already; they keep their place\):\n +acme/widget#240$"
        ),
        "{}",
        pinned.out
    );
    // After `pin --clear` the base is the tracked `main`, which does not
    // contain the release: the report says nothing about it, so the PR that
    // `main` still needs takes part again.
    assert_eq!(run(&mut w, &["pin", "--clear"]).code, 0);
    let unpinned = run(&mut w, &["move", "--propose"]);
    assert_eq!(unpinned.code, 0, "{}", unpinned.all());
    assert!(
        !unpinned.out.contains("skipped (in upstream already"),
        "{}",
        unpinned.out
    );
    assert!(unpinned.out.contains("acme/widget#240"), "{}", unpinned.out);
    // Once the release is merged into `main`, the same report counts again.
    git(&w, &w.seed, &["merge", "-q", "--no-edit", "rel"]);
    git(&w, &w.seed, &["push", "-q", "origin", "main"]);
    git(&w, &w.clone, &["fetch", "-q", "upstream"]);
    let merged = run(&mut w, &["move", "--propose"]);
    assert_eq!(merged.code, 0, "{}", merged.all());
    assert!(
        matches(
            &merged.out,
            r"skipped \(in upstream already; they keep their place\):\n +acme/widget#240$"
        ),
        "{}",
        merged.out
    );
    assert_ne!(head, squash, "the squash is a different commit than the PR head");
}
