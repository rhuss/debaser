//! `debaser push` (spec 013, US2 and US3): one command pushes what waits,
//! the build branch included, with the leases of today's pushes.

use std::fs;

use crate::common::*;

#[track_caller]
pub(crate) fn has(hay: &str, needle: &str) {
    assert!(hay.contains(needle), "{needle:?} not in:\n{hay}");
}

#[track_caller]
pub(crate) fn lacks(hay: &str, needle: &str) {
    assert!(!hay.contains(needle), "{needle:?} in:\n{hay}");
}

#[track_caller]
pub(crate) fn code(r: &Run, code: i32) {
    assert_eq!(r.code, code, "{}", r.all());
}

pub(crate) fn tip_of(w: &World, rev: &str) -> String {
    tip(w, rev).unwrap_or_else(|| panic!("no {rev}"))
}

/// `refs/debaser/unpushed_build`, when it exists.
fn unpushed(w: &World) -> Option<String> {
    try_git(
        w,
        &w.clone,
        &["rev-parse", "--verify", "-q", "refs/debaser/unpushed_build"],
    )
}

/// [`refusing_world`] after a `build --push` whose pushes were all refused:
/// `two` and the build branch wait for a push.
pub(crate) fn after_refused_build() -> World {
    let mut w = refusing_world();
    code(&run(&mut w, &["build", "--rebase", "all", "--push"]), 1);
    assert_eq!(unpushed(&w).as_deref(), Some(tip_of(&w, "debaser").as_str()));
    w
}

/// US2: `debaser push` pushes every own branch that waits and the build
/// branch, with their leases; afterwards nothing waits.
#[test]
fn debaser_push_pushes_every_waiting_branch_and_the_build_branch() {
    let mut w = after_refused_build();
    take_pushes(&fork(&w));
    let pushed = run(&mut w, &["push"]);
    code(&pushed, 0);
    assert_eq!(
        pushed.out,
        "debaser: pushed 2 branches to origin\n  pushed two to origin\n  pushed debaser to origin\n"
    );
    assert_eq!(on_fork(&w, "two"), tip_of(&w, "two"));
    assert_eq!(on_fork(&w, "debaser"), tip_of(&w, "debaser"));
    assert_eq!(unpushed(&w), None);
    // No refusal: no logs kept.
    let reports = dir_of(&w).join("reports");
    assert!(
        !fs::read_dir(&reports)
            .unwrap()
            .flatten()
            .any(|e| e.file_name().to_string_lossy().starts_with("push-")),
        "a push- directory is left"
    );
    let status = run(&mut w, &["status"]);
    code(&status, 0);
    lacks(&status.out, "was rebased earlier");
    lacks(&status.out, "push pending");
    // Nothing waits now: the headline, exit 0, nothing changed.
    let before = refs(&w);
    let again = run(&mut w, &["push"]);
    code(&again, 0);
    assert_eq!(again.out, "debaser: nothing waits for a push\n");
    assert_eq!(refs(&w), before);
    // A named branch that does not wait.
    let named = run(&mut w, &["push", "one"]);
    code(&named, 0);
    assert_eq!(named.out, "debaser: nothing waits for a push\n  one: nothing to push\n");
}

/// FR-009: names restrict the push; a name that is neither an own branch
/// nor the build branch fails the command before anything is pushed.
#[test]
fn debaser_push_with_names_pushes_only_those_and_refuses_unknown_names() {
    let mut w = after_refused_build();
    take_pushes(&fork(&w));
    let before = refs(&w);
    for args in [&["push", "ghost"][..], &["push", "two", "ghost"]] {
        let refused = run(&mut w, args);
        code(&refused, 1);
        has(
            &refused.err,
            "debaser: ghost is neither an own branch of the patch list nor the build branch\n",
        );
        assert_eq!(refs(&w), before);
    }
    let several = run(&mut w, &["push", "ghost", "spook"]);
    code(&several, 1);
    has(
        &several.err,
        "debaser: ghost, spook are neither own branches of the patch list nor the build branch\n",
    );
    let two = run(&mut w, &["push", "two", "one"]);
    code(&two, 0);
    assert_eq!(
        two.out,
        "debaser: pushed 1 branch to origin\n  pushed two to origin\n  one: nothing to push\n"
    );
    assert_eq!(on_fork(&w, "two"), tip_of(&w, "two"));
    // The build branch still waits.
    assert!(unpushed(&w).is_some());
    let build = run(&mut w, &["push", "debaser"]);
    code(&build, 0);
    assert_eq!(
        build.out,
        "debaser: pushed 1 branch to origin\n  pushed debaser to origin\n"
    );
    assert_eq!(unpushed(&w), None);
}

/// FR-010: a refusal names its reason and its log, keeps the branch waiting
/// and ends with exit 1.
#[test]
fn a_refused_debaser_push_keeps_the_branch_waiting_with_its_log() {
    let mut w = after_refused_build();
    let refused = run(&mut w, &["push"]);
    code(&refused, 1);
    let out = &refused.out;
    has(out, "debaser: pushed 0 of 2 branches waiting for a push\n");
    has(
        out,
        &format!(
            "  push of two refused: ! [remote rejected] {} -> two (pre-receive hook declined) (",
            tip_of(&w, "two")
        ),
    );
    has(out, "/rebase/two-push.log)\n  retry: debaser push two\n");
    has(
        out,
        "  push of debaser to origin failed: ! [remote rejected] debaser -> debaser (pre-receive hook declined) (",
    );
    has(out, "/push.log)\n  retry: debaser push debaser\n");
    let reports = dir_of(&w).join("reports");
    let kept: Vec<String> = fs::read_dir(&reports)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with("push-"))
        .collect();
    assert_eq!(kept.len(), 1, "{kept:?}");
    let dir = reports.join(&kept[0]);
    assert!(read(dir.join("rebase/two-push.log")).contains("refused for the test"));
    assert!(read(dir.join("push.log")).contains("refused for the test"));
    // Still waiting.
    assert!(unpushed(&w).is_some());
    let status = run(&mut w, &["status"]);
    has(&status.out, "two was rebased earlier");
}

/// FR-009: the build branch waits only at the tip whose push failed, and
/// only while origin does not have it.
#[test]
fn a_build_branch_that_moved_or_reached_origin_another_way_is_not_pushed() {
    let mut w = after_refused_build();
    take_pushes(&fork(&w));
    // Moved since: the branch no longer holds the tip whose push failed.
    git(&w, &w.clone, &["update-ref", "refs/heads/debaser", "debaser~1"]);
    let moved = run(&mut w, &["push", "debaser"]);
    code(&moved, 0);
    assert_eq!(
        moved.out,
        "debaser: nothing waits for a push\n  debaser: nothing to push\n"
    );
    assert_eq!(on_fork(&w, "debaser"), "");
    // A plain push drops the record of the push that no longer waits.
    let plain = run(&mut w, &["push"]);
    code(&plain, 0);
    assert_eq!(
        plain.out,
        "debaser: pushed 1 branch to origin\n  pushed two to origin\n"
    );
    assert_eq!(unpushed(&w), None);
    // Pushed by hand: the tracking ref holds it.
    let mut w = after_refused_build();
    take_pushes(&fork(&w));
    git(&w, &w.clone, &["push", "-q", "origin", "debaser:debaser"]);
    git(&w, &w.clone, &["fetch", "-q", "origin"]);
    let pushed = run(&mut w, &["push", "debaser"]);
    code(&pushed, 0);
    assert_eq!(
        pushed.out,
        "debaser: nothing waits for a push\n  debaser: nothing to push\n"
    );
}

/// FR-009a: refused while a run is stopped, as `debaser publish` is.
#[test]
fn debaser_push_is_refused_while_a_run_is_stopped() {
    let mut w = world();
    conflicting(&mut w);
    configure(&w, &["left", "right"], Extra::default());
    code(&run(&mut w, &["build"]), 2);
    let refused = run(&mut w, &["push"]);
    code(&refused, 1);
    has(&refused.err, "debaser: a run is stopped or in progress");
}

/// SC-002: every `push:` and `retry:` command a run prints runs as pasted
/// and pushes its branch.
#[test]
fn each_printed_push_and_retry_command_pushes_its_branch() {
    // `retry:` after the refused build, once the fork takes pushes again.
    let mut w = refusing_world();
    let built = run(&mut w, &["build", "--rebase", "all", "--push"]);
    code(&built, 1);
    let retried: Vec<&str> = built.out.lines().filter_map(|l| l.strip_prefix("  retry: ")).collect();
    assert_eq!(retried, ["debaser push two", "debaser push debaser"]);
    take_pushes(&fork(&w));
    for command in &retried {
        let words: Vec<&str> = command.split(' ').collect();
        assert_eq!(words[0], "debaser", "{command}");
        code(&run(&mut w, &words[1..]), 0);
    }
    assert_eq!(on_fork(&w, "two"), tip_of(&w, "two"));
    assert_eq!(on_fork(&w, "debaser"), tip_of(&w, "debaser"));
    // `push:` of a rebase run without `--push` and without a terminal.
    let mut v = world();
    branch(&mut v, "mine", &[("mine.txt", "mine\n")]);
    upstream_moves(&mut v, &[("up.txt", "up\n")]);
    configure_own(&v, &["mine"], Extra::default());
    let rebased = run(&mut v, &["rebase"]);
    code(&rebased, 0);
    let printed: Vec<&str> = rebased.out.lines().filter_map(|l| l.strip_prefix("  push: ")).collect();
    assert_eq!(printed, ["debaser push mine"]);
    for command in &printed {
        let words: Vec<&str> = command.split(' ').collect();
        code(&run(&mut v, &words[1..]), 0);
    }
    assert_eq!(on_fork(&v, "mine"), tip_of(&v, "mine"));
}

// --- spec 013, US3: an agent's fix waits for review -------------------------

/// Own branches `mine` and `other` behind upstream; the check fails on
/// `mine` once rebased, and the stand-in harness fixes it with a commit.
pub(crate) fn fixed_world() -> World {
    harness_world("echo new > mine.txt", None)
}

/// [`fixed_world`] with the stand-in harness running `fix`, and the recipe's
/// after-build command `after` when given.
pub(crate) fn harness_world(fix: &str, after: Option<&str>) -> World {
    let mut w = world();
    branch(&mut w, "mine", &[("mine.txt", "old\n")]);
    branch(&mut w, "other", &[("other.txt", "other\n")]);
    upstream_moves(&mut w, &[("up.txt", "up\n")]);
    let h = stub_harness(&w, fix);
    let mut recipe = with_step(
        "test",
        &[
            "sh",
            "-c",
            "echo 'both files'; ! { test -f up.txt && grep -q old mine.txt; }",
        ],
    );
    if let Some(after) = after {
        recipe.after_install = Some(vec!["sh".into(), "-c".into(), after.into()]);
    }
    configure_own(
        &w,
        &["mine", "other"],
        Extra {
            list: serde_json::json!({ "harness": { "command": h.command() } }),
            ..Extra::recipe(recipe)
        },
    );
    w
}

/// Git's short id of `rev` in the clone.
pub(crate) fn short(w: &World, rev: &str) -> String {
    git(w, &w.clone, &["rev-parse", "--short", rev])
}

/// `fixes.json` as JSON, when it exists.
pub(crate) fn record(w: &World) -> Option<serde_json::Value> {
    let path = dir_of(w).join("fixes.json");
    path.exists().then(|| serde_json::from_str(&read(&path)).unwrap())
}

/// The command under `label` in the `agent fixes to review:` block of `out`.
#[track_caller]
fn command_under(out: &str, label: &str) -> String {
    let lines: Vec<&str> = out.lines().collect();
    let at = lines
        .iter()
        .position(|l| l.trim_start().starts_with(label))
        .unwrap_or_else(|| panic!("no {label:?} in:\n{out}"));
    lines[at + 1].trim().to_string()
}

/// [`fixed_world`] after `build --rebase all --push` held `mine` back.
pub(crate) fn after_held_build() -> (World, Run) {
    let mut w = fixed_world();
    let built = run(&mut w, &["build", "--rebase", "all", "--push"]);
    code(&built, 0);
    (w, built)
}

/// US3, SC-003: a build pushes every own branch but the one whose agent
/// fix nobody accepted; the details, the report and result.json name it.
#[test]
fn a_build_holds_back_a_branch_with_an_agent_fix_and_pushes_the_rest() {
    let (w, built) = after_held_build();
    let fix = tip_of(&w, "mine");
    let id = short(&w, &fix);
    assert_eq!(on_fork(&w, "mine"), "", "SC-003");
    assert_eq!(on_fork(&w, "other"), tip_of(&w, "other"));
    assert_eq!(on_fork(&w, "debaser"), tip_of(&w, "debaser"));
    has(
        &built.err,
        &format!("debaser: holding back mine: the agent fixed its checks in {id}; review them first (git show {id})\n"),
    );
    let out = &built.out;
    has(
        out,
        &format!("the agent fixed its checks in {id}, held for your review"),
    );
    has(
        out,
        &format!(
            "  agent fixes to review:\n    mine: not pushed until you accept the agent's fixes\n      look at them:\n        git show {id}\n      accept them and push:\n        debaser push mine\n      reject them and keep the rebase:\n        git branch -f mine {}\n",
            short(&w, "mine~1")
        ),
    );
    lacks(out, "  push: debaser push mine");
    let report = read(latest(&w).join("report.md"));
    has(
        &report,
        "\n## Agent fixes to review\n\n- mine: not pushed until you accept the agent's fixes\n",
    );
    has(
        &report,
        "- mine is held for review of its agent fixes (see \"Agent fixes to review\")",
    );
    let doc: serde_json::Value = serde_json::from_str(&read(latest(&w).join("result.json"))).unwrap();
    let entry = doc["result"]["patches"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["display"] == "mine")
        .unwrap()
        .clone();
    assert_eq!(entry["fixes"], serde_json::json!([fix]));
    assert_eq!(entry["fixesAccepted"], serde_json::json!(false));
    let rec = record(&w).expect("fixes.json");
    assert_eq!(rec["branches"]["mine"]["fixes"][0]["commit"], serde_json::json!(fix));
    assert_eq!(rec["branches"]["mine"]["accepted"], serde_json::json!(false));
    assert_eq!(
        try_git(&w, &w.clone, &["rev-parse", "refs/debaser/rebased/mine"]),
        Some(git(&w, &w.clone, &["rev-parse", "mine~1"]))
    );
}

/// US3 on the live view: the `!` item names each fix and the accept command.
#[test]
fn a_live_build_names_the_held_branch_and_its_fix() {
    let mut w = fixed_world();
    let result = run_with(&mut w, With::live(), &["build", "--rebase", "all", "--push"]);
    code(&result, 0);
    let out = unpainted(&result.out);
    let card = &out[out.rfind("✓ built").expect("the card")..];
    let id = short(&w, "mine");
    has(card, " ! needs you\n");
    has(
        card,
        "   ! 1 branch has agent fixes to review and was not pushed; the details say how to reject them\n",
    );
    has(card, &format!("\n       mine: git show {id}\n"));
    has(card, "\n       accept and push: debaser push mine\n");
    has(card, "   2 branches pushed to origin\n");
}

/// FR-014: without a terminal a plain `debaser push` skips the held branch
/// with a note; on a terminal it asks; naming the branch accepts its fixes.
#[test]
fn debaser_push_holds_asks_or_accepts_by_name() {
    let (mut w, _) = after_held_build();
    let id = short(&w, "mine");
    let skipped = run(&mut w, &["push"]);
    code(&skipped, 0);
    assert_eq!(
        skipped.out,
        format!(
            "debaser: pushed 0 of 1 branch waiting for a push\n  not pushed mine: the agent's fixes wait for your review\n    git show {id}\n    accept them and push: debaser push mine\n"
        )
    );
    assert_eq!(on_fork(&w, "mine"), "");
    let no = run_with(&mut w, With::answers(&["n"]), &["push"]);
    code(&no, 0);
    has(
        &no.out,
        &format!("mine has fixes the agent made after its rebase:\n  {id} fix: pass test on upstream "),
    );
    has(&no.out, "Accept them and push mine? [y/N]");
    assert_eq!(on_fork(&w, "mine"), "");
    assert_eq!(
        record(&w).unwrap()["branches"]["mine"]["accepted"],
        serde_json::json!(false)
    );
    let yes = run_with(&mut w, With::answers(&["y"]), &["push"]);
    code(&yes, 0);
    has(
        &yes.out,
        &format!("  pushed mine to origin with the agent's fixes ({id})\n"),
    );
    assert_eq!(on_fork(&w, "mine"), tip_of(&w, "mine"));
    assert_eq!(record(&w), None);
    // Named: pushed without a question.
    let (mut w, _) = after_held_build();
    let named = run(&mut w, &["push", "mine"]);
    code(&named, 0);
    assert_eq!(
        named.out,
        format!("debaser: pushed 1 branch to origin\n  pushed mine to origin with the agent's fixes ({id})\n")
    );
    assert_eq!(on_fork(&w, "mine"), tip_of(&w, "mine"));
}

/// FR-015, FR-016: the printed reject drops the fix and keeps the branch
/// waiting; an accepted branch whose push is refused stays accepted.
#[test]
fn the_printed_reject_keeps_the_rebase_waiting_and_acceptance_outlives_a_refusal() {
    let (mut w, built) = after_held_build();
    let base = git(&w, &w.clone, &["rev-parse", "mine~1"]);
    let reject = command_under(&built.out, "reject them and keep the rebase");
    let words: Vec<&str> = reject.split(' ').collect();
    assert_eq!(words[..3], ["git", "branch", "-f"], "{reject}");
    git(&w, &w.clone, &words[1..]);
    assert_eq!(tip_of(&w, "mine"), base);
    let pushed = run(&mut w, &["push"]);
    code(&pushed, 0);
    assert_eq!(
        pushed.out,
        "debaser: pushed 1 branch to origin\n  pushed mine to origin\n"
    );
    assert_eq!(on_fork(&w, "mine"), base);
    // Accepted, refused, then pushed without a question.
    let (mut w, _) = after_held_build();
    refuse_pushes(&fork(&w), "refused for the test");
    code(&run(&mut w, &["push", "mine"]), 1);
    assert_eq!(
        record(&w).unwrap()["branches"]["mine"]["accepted"],
        serde_json::json!(true)
    );
    take_pushes(&fork(&w));
    let again = run(&mut w, &["push"]);
    code(&again, 0);
    has(&again.out, "  pushed mine to origin with the agent's fixes (");
    assert_eq!(on_fork(&w, "mine"), tip_of(&w, "mine"));
}

/// FR-015: with a commit of the user's after the fix, the reject is
/// `rebase -i`; deleting the fix's line keeps the user's commit and the
/// branch still waits for a push.
#[test]
fn a_user_commit_after_the_fix_gets_rebase_i_which_keeps_it() {
    let (mut w, _) = after_held_build();
    let fix = tip_of(&w, "mine");
    let tree = checked_out(&w, "mine");
    commit(&w, &tree, &[("mine2.txt", "mine\n")], "mine: mine");
    let again = run(&mut w, &["rebase"]);
    code(&again, 0);
    let reject = command_under(&again.out, "reject them and keep the rebase: later commits");
    has(
        &again.out,
        &format!("delete only the line of {} in the editor:", short(&w, &fix)),
    );
    let words: Vec<&str> = reject.split(' ').collect();
    assert_eq!(
        (words[0], words[1], words[3], words[4]),
        ("git", "-C", "rebase", "-i"),
        "{reject}"
    );
    let out = std::process::Command::new("git")
        .args(&words[1..])
        .current_dir(&w.clone)
        .env("GIT_SEQUENCE_EDITOR", format!("sed -i.bak '/{}/d'", &fix[..7]))
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let log = git(&w, &w.clone, &["log", "--format=%s", "-3", "mine"]);
    has(&log, "mine: mine");
    lacks(&log, "fix: pass test");
    let pushed = run(&mut w, &["push"]);
    code(&pushed, 0);
    has(&pushed.out, "  pushed mine to origin\n");
    assert_eq!(on_fork(&w, "mine"), tip_of(&w, "mine"));
}

/// FR-012a: a later rebase keeps the unaccepted fix, found again by its
/// subject; a pending branch behind upstream again stays held too.
#[test]
fn a_held_branch_rebased_again_or_behind_upstream_again_stays_held() {
    let (mut w, _) = after_held_build();
    let old = tip_of(&w, "mine");
    upstream_moves(&mut w, &[("up2.txt", "up\n")]);
    let again = run(&mut w, &["rebase"]);
    code(&again, 0);
    let new = tip_of(&w, "mine");
    assert_ne!(new, old);
    let rec = record(&w).unwrap();
    assert_eq!(rec["branches"]["mine"]["fixes"][0]["commit"], serde_json::json!(new));
    assert_eq!(rec["branches"]["mine"]["accepted"], serde_json::json!(false));
    has(&again.out, &format!("        git show {}\n", short(&w, &new)));
    assert_eq!(on_fork(&w, "mine"), "");
    // The record and the rebase ref name the same new base (FR-015).
    let base = git(&w, &w.clone, &["rev-parse", "mine~1"]);
    assert_eq!(rec["branches"]["mine"]["base"], serde_json::json!(base));
    assert_eq!(
        try_git(&w, &w.clone, &["rev-parse", "refs/debaser/rebased/mine"]),
        Some(base.clone())
    );
    // Its printed reject still leaves the rebase waiting for a push.
    let reject = command_under(&again.out, "reject them and keep the rebase");
    let words: Vec<&str> = reject.split(' ').collect();
    git(&w, &w.clone, &words[1..]);
    let pushed = run(&mut w, &["push"]);
    code(&pushed, 0);
    has(&pushed.out, "  pushed mine to origin\n");
    assert_eq!(on_fork(&w, "mine"), base);
    // Only upstream is fetched: the held branch is behind it, a pending target.
    let (mut w, _) = after_held_build();
    upstream_moves(&mut w, &[("up3.txt", "up\n")]);
    git(&w, &w.clone, &["fetch", "-q", "upstream"]);
    let pushed = run(&mut w, &["push"]);
    code(&pushed, 0);
    has(
        &pushed.out,
        "  not pushed mine: the agent's fixes wait for your review\n",
    );
    assert_eq!(on_fork(&w, "mine"), "", "SC-003");
}

/// Never treated as empty: an unreadable record stops a build and `debaser
/// push`, and stays as it is.
#[test]
fn an_unreadable_record_stops_a_build_and_debaser_push() {
    let mut w = fixed_world();
    let path = dir_of(&w).join("fixes.json");
    fs::write(&path, "{ nope").unwrap();
    let message = format!("cannot read {}: ", path.display());
    for args in [&["build", "--rebase", "all"][..], &["push"]] {
        let r = run(&mut w, args);
        code(&r, 1);
        has(&r.err, &message);
        has(
            &r.err,
            "; fix or remove it: it records which agent fixes wait for review\n",
        );
        assert_eq!(read(&path), "{ nope");
    }
}

// --- spec 013, US4: accepting fixes without being asked ---------------------

/// FR-017: `--accept-fixes` with a push pushes the branch with its fixes,
/// says so, and records them as accepted; on the live view a done line
/// names them.
#[test]
fn accept_fixes_pushes_the_fixed_branch_in_a_build_and_a_rebase_run() {
    let mut w = fixed_world();
    let built = run(&mut w, &["build", "--rebase", "all", "--push", "--accept-fixes"]);
    code(&built, 0);
    let id = short(&w, "mine");
    has(
        &built.err,
        &format!("debaser: pushing mine with the agent's fixes in {id} (--accept-fixes)\n"),
    );
    lacks(&built.err, "holding back");
    assert_eq!(on_fork(&w, "mine"), tip_of(&w, "mine"));
    assert_eq!(on_fork(&w, "other"), tip_of(&w, "other"));
    has(&built.out, &format!("the agent fixed its checks in {id} (accepted)"));
    let doc: serde_json::Value = serde_json::from_str(&read(latest(&w).join("result.json"))).unwrap();
    let mine = doc["result"]["patches"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["display"] == "mine")
        .unwrap()
        .clone();
    assert_eq!(mine["fixesAccepted"], serde_json::json!(true));
    assert_eq!(record(&w), None);
    // The live view: a done line with the branch and its fix.
    let mut w = fixed_world();
    let live = run_with(
        &mut w,
        With::live(),
        &["build", "--rebase", "all", "--push", "--accept-fixes"],
    );
    code(&live, 0);
    let out = unpainted(&live.out);
    let card = &out[out.rfind("✓ built").expect("the card")..];
    has(
        card,
        &format!("   pushed with accepted agent fixes: mine ({})\n", short(&w, "mine")),
    );
    lacks(card, "needs you");
    // A rebase run the same.
    let mut w = fixed_world();
    let rebased = run(&mut w, &["rebase", "--push", "--accept-fixes"]);
    code(&rebased, 0);
    has(&rebased.err, "debaser: pushing mine with the agent's fixes in ");
    assert_eq!(on_fork(&w, "mine"), tip_of(&w, "mine"));
}

/// FR-017: a stopped run continued with a plain `continue` keeps
/// `--accept-fixes`, as it keeps `--push`.
#[test]
fn continue_keeps_accept_fixes() {
    let mut w = fixed_world();
    conflicting(&mut w);
    configure_own(
        &w,
        &["mine", "other", "left", "right"],
        Extra {
            list: serde_json::json!({ "harness": { "command": stub_harness(&w, "echo new > mine.txt").command() } }),
            ..Extra::recipe(with_step(
                "test",
                &[
                    "sh",
                    "-c",
                    "echo 'both files'; ! { test -f up.txt && grep -q old mine.txt; }",
                ],
            ))
        },
    );
    // The stand-in harness can't resolve the merge conflict: the run stops there.
    let stopped = run(&mut w, &["build", "--rebase", "all", "--push", "--accept-fixes"]);
    assert_eq!(stopped.code, 5, "{}", stopped.all());
    assert!(state(&w).expect("a stopped run").accept_fixes);
    git(&w, &w.clone, &["checkout", "-q", "--theirs", "base.txt"]);
    git(&w, &w.clone, &["add", "base.txt"]);
    let done = run(&mut w, &["continue"]);
    code(&done, 0);
    has(&done.err, "debaser: pushing mine with the agent's fixes in ");
    assert_eq!(on_fork(&w, "mine"), tip_of(&w, "mine"));
}

/// Edge case: without a push `--accept-fixes` accepts nothing; `debaser
/// push --accept-fixes` without a terminal pushes the held branch.
#[test]
fn accept_fixes_without_a_push_accepts_nothing_and_debaser_push_takes_it_too() {
    let mut w = fixed_world();
    let built = run(&mut w, &["build", "--rebase", "all", "--accept-fixes"]);
    code(&built, 0);
    assert_eq!(on_fork(&w, "mine"), "");
    assert_eq!(on_fork(&w, "other"), "");
    assert_eq!(
        record(&w).unwrap()["branches"]["mine"]["accepted"],
        serde_json::json!(false)
    );
    let pushed = run(&mut w, &["push", "--accept-fixes"]);
    code(&pushed, 0);
    has(&pushed.out, "  pushed mine to origin with the agent's fixes (");
    has(&pushed.out, "  pushed other to origin\n");
    assert_eq!(on_fork(&w, "mine"), tip_of(&w, "mine"));
    assert_eq!(record(&w), None);
}

/// SC-003 in later runs: a held branch that still waits is held back by
/// the next `build --push` and `rebase --push` as by the run that made its
/// fix, also when that run rebases it again.
#[test]
fn later_builds_and_rebase_runs_with_a_push_never_push_the_held_branch() {
    let (mut w, _) = after_held_build();
    for args in [&["build", "--rebase", "all", "--push"][..], &["rebase", "--push"]] {
        let again = run(&mut w, args);
        code(&again, 0);
        has(&again.err, "debaser: holding back mine: ");
        assert_eq!(on_fork(&w, "mine"), "", "{args:?}");
    }
    upstream_moves(&mut w, &[("up2.txt", "up\n")]);
    let rebased = run(&mut w, &["rebase", "--push"]);
    code(&rebased, 0);
    has(&rebased.err, "debaser: holding back mine: ");
    assert_eq!(on_fork(&w, "mine"), "", "SC-003");
    assert_eq!(
        record(&w).unwrap()["branches"]["mine"]["accepted"],
        serde_json::json!(false)
    );
}

/// The push question names only the branches it pushes: a yes pushes them
/// and leaves the held branch alone.
#[test]
fn the_push_question_names_only_the_branches_it_pushes() {
    let mut w = fixed_world();
    let asked = run_with(&mut w, With::answers(&["y"]), &["rebase"]);
    code(&asked, 0);
    has(&asked.out, "Force-push 1 rebased branch to origin (other)? [y/N]");
    assert_eq!(on_fork(&w, "other"), tip_of(&w, "other"));
    assert_eq!(on_fork(&w, "mine"), "", "SC-003");
}

/// SC-003 when origin's copy goes away (a merged PR whose head branch was
/// deleted): the branch is no pending push any more, and the build that
/// rebases it again still holds its fix.
#[test]
fn a_held_branch_whose_copy_on_origin_went_away_stays_held() {
    let mut w = fixed_world();
    git(&w, &w.clone, &["push", "-q", "origin", "mine"]);
    let old = tip_of(&w, "mine");
    code(&run(&mut w, &["build", "--rebase", "all", "--push"]), 0);
    assert_eq!(on_fork(&w, "mine"), old);
    git(&w, &w.clone, &["push", "-q", "origin", "--delete", "mine"]);
    upstream_moves(&mut w, &[("up2.txt", "up\n")]);
    let again = run(&mut w, &["build", "--rebase", "all", "--push"]);
    code(&again, 0);
    has(&again.err, "debaser: holding back mine: ");
    assert_eq!(on_fork(&w, "mine"), "", "SC-003");
    let pushed = run(&mut w, &["push"]);
    code(&pushed, 0);
    has(
        &pushed.out,
        "  not pushed mine: the agent's fixes wait for your review\n",
    );
    assert_eq!(on_fork(&w, "mine"), "", "SC-003");
}

/// US2 AS1: `debaser push` pushes with the lease of the rebase: a commit
/// another machine pushed since is never overwritten, and the branch waits.
#[test]
fn debaser_push_keeps_the_lease_of_the_rebase() {
    let mut w = after_refused_build();
    take_pushes(&fork(&w));
    // Another machine pushes a commit to `two`; this clone has not fetched it.
    let theirs = other_machine_commits(&w, "two", &[("theirs.txt", "theirs\n")], "theirs");
    let refused = run(&mut w, &["push", "two"]);
    code(&refused, 1);
    has(&refused.out, "  push of two refused: ");
    has(&refused.out, "  retry: debaser push two\n");
    assert_eq!(on_fork(&w, "two"), theirs);
    let status = run(&mut w, &["status"]);
    has(&status.out, "two was rebased earlier; push it with: debaser push two");
}

/// FR-014, US3 AS4: without a terminal a plain `debaser push` skips the
/// held branch with its note and pushes every other one.
#[test]
fn a_plain_debaser_push_skips_the_held_branch_and_pushes_the_rest() {
    let mut w = fixed_world();
    code(&run(&mut w, &["build", "--rebase", "all"]), 0);
    assert_eq!(
        (on_fork(&w, "mine"), on_fork(&w, "other")),
        (String::new(), String::new())
    );
    let pushed = run(&mut w, &["push"]);
    code(&pushed, 0);
    has(&pushed.out, "debaser: pushed 1 of 2 branches waiting for a push\n");
    has(
        &pushed.out,
        "  not pushed mine: the agent's fixes wait for your review\n",
    );
    has(&pushed.out, "  pushed other to origin\n");
    has(&pushed.err, "debaser: pushing other to origin\n");
    assert_eq!(on_fork(&w, "other"), tip_of(&w, "other"));
    assert_eq!(on_fork(&w, "mine"), "", "SC-003");
}

/// SC-003: a fix the user rewrote without removing it (an amend that keeps
/// its subject and author time) is still the agent's and still held.
#[test]
fn an_amended_fix_is_still_held() {
    let (mut w, _) = after_held_build();
    let tree = checked_out(&w, "mine");
    fs::write(tree.join("mine.txt"), "newer\n").unwrap();
    git(&w, &tree, &["commit", "-q", "-a", "--amend", "--no-edit"]);
    let pushed = run(&mut w, &["push"]);
    code(&pushed, 0);
    has(
        &pushed.out,
        "  not pushed mine: the agent's fixes wait for your review\n",
    );
    has(&pushed.out, &format!("    git show {}\n", short(&w, "mine")));
    assert_eq!(on_fork(&w, "mine"), "", "SC-003");
}

/// FR-015, SC-002: in a worktree the reject is `git -C <w> reset --keep`;
/// run through a shell as printed by `status`, it drops the fix, and the
/// branch is pushed at the rebase.
#[test]
fn the_reject_in_a_worktree_runs_in_a_shell_and_keeps_the_rebase_waiting() {
    let (mut w, _) = after_held_build();
    let base = git(&w, &w.clone, &["rev-parse", "mine~1"]);
    checked_out(&w, "mine");
    let status = run(&mut w, &["status"]);
    let reject = command_under(&status.out, "reject them and keep the rebase");
    assert!(
        reject.starts_with("git -C ") && reject.contains(" reset --keep "),
        "{reject}"
    );
    let out = std::process::Command::new("sh")
        .args(["-c", &reject])
        .current_dir(&w.clone)
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert_eq!(tip_of(&w, "mine"), base);
    let pushed = run(&mut w, &["push"]);
    code(&pushed, 0);
    has(&pushed.out, "  pushed mine to origin\n");
    assert_eq!(on_fork(&w, "mine"), base);
}

/// FR-012a, SC-003: a held branch that moves while this run rebases it
/// again keeps the record it had (the bridge written before the refs is
/// put back), and the run still names its fix to review.
#[test]
fn a_held_branch_that_moves_during_its_rebase_keeps_its_record_and_its_review() {
    let (mut w, _) = after_held_build();
    let fix = tip_of(&w, "mine");
    let before = record(&w).unwrap();
    // A commit of the user's on top of the fix, made while the checks run.
    let tree = git(&w, &w.clone, &["rev-parse", "mine^{tree}"]);
    let theirs = git(&w, &w.clone, &["commit-tree", &tree, "-p", &fix, "-m", "user"]);
    configure_own(
        &w,
        &["mine", "other"],
        Extra::recipe(with_step(
            "test",
            &["sh", "-c", &format!("git update-ref refs/heads/mine {theirs}")],
        )),
    );
    upstream_moves(&mut w, &[("up2.txt", "up\n")]);
    let again = run(&mut w, &["rebase"]);
    code(&again, 0);
    has(&again.out, "mine: skipped: the branch moved while it was rebased");
    assert_eq!(tip_of(&w, "mine"), theirs);
    assert_eq!(record(&w).unwrap(), before);
    has(
        &again.out,
        "  agent fixes to review:\n    mine: not pushed until you accept the agent's fixes\n",
    );
    has(&again.out, &format!("        git show {}\n", short(&w, &fix)));
    let pushed = run(&mut w, &["push"]);
    code(&pushed, 0);
    has(
        &pushed.out,
        "  not pushed mine: the agent's fixes wait for your review\n",
    );
    assert_eq!(on_fork(&w, "mine"), "", "SC-003");
}

/// Entries that hold nothing go: after the printed reject, a `debaser push`
/// that is refused still drops the branch's entry from the record.
#[test]
fn debaser_push_drops_the_entry_of_a_branch_whose_fixes_were_rejected() {
    let (mut w, built) = after_held_build();
    let reject = command_under(&built.out, "reject them and keep the rebase");
    let words: Vec<&str> = reject.split(' ').collect();
    git(&w, &w.clone, &words[1..]);
    refuse_pushes(&fork(&w), "refused for the test");
    code(&run(&mut w, &["push"]), 1);
    assert_eq!(record(&w), None);
}

/// [`fixed_world`] with `mine` checked out in a worktree of its own and a
/// check that, once the harness fixed it, runs `change` in that worktree
/// while it runs (an agent working there), then passes or, with `fail`,
/// fails until the returned file exists.
fn worktree_world(change: &str, fail: bool) -> (World, std::path::PathBuf, std::path::PathBuf) {
    let mut w = world();
    branch(&mut w, "mine", &[("mine.txt", "old\n")]);
    let tree = checked_out(&w, "mine");
    upstream_moves(&mut w, &[("up.txt", "up\n")]);
    let h = stub_harness(&w, "echo new > mine.txt");
    let marker = text(&fresh(&w, "commit").join("done"));
    let mended = fresh(&w, "mended").join("go");
    let end = if fail {
        format!("test -f \"{}\"", text(&mended))
    } else {
        "true".to_string()
    };
    let check = format!(
        "if test -f up.txt && grep -q old mine.txt; then exit 1; fi; if [ ! -f \"{marker}\" ]; then {change}; touch \"{marker}\"; fi; {end}"
    );
    configure_own(
        &w,
        &["mine"],
        Extra {
            list: serde_json::json!({ "harness": { "command": h.command() } }),
            ..Extra::recipe(with_step("test", &["sh", "-c", &check]))
        },
    );
    (w, mended, tree)
}

/// A commit of the user's in the worktree.
const USER_COMMIT: &str = "echo x > extra.txt; git add extra.txt; git commit -q -m meanwhile";

/// SC-003 for a branch rebased in its own worktree that keeps the agent's
/// fix because the worktree changed during the checks, whether they then
/// pass or fail: the record names the fix, the run shows it for review,
/// and a later rebase with a push holds the branch.
#[test]
fn a_fix_a_worktree_kept_while_it_changed_during_the_checks_stays_held() {
    for fail in [false, true] {
        let (mut w, mended, _) = worktree_world(USER_COMMIT, fail);
        let rebased = run(&mut w, &["rebase", "--in-worktree"]);
        code(&rebased, 0);
        let fix = git(&w, &w.clone, &["rev-parse", "mine~1"]);
        if fail {
            has(&rebased.out, "mine: not rebased: ");
        } else {
            has(
                &rebased.out,
                "changed during the checks; mine keeps its rebased tip, unchecked",
            );
        }
        // Named for review; a commit after the fix is the user's, so the
        // reject keeps it (`rebase -i`, never a reset).
        has(&rebased.out, &format!("        git show {}\n", short(&w, &fix)));
        has(
            &rebased.out,
            "reject them and keep the rebase: later commits on the branch are yours",
        );
        // No rebase of it waits for a push: no command that would accept it.
        lacks(&rebased.out, "accept them and push:");
        let rec = record(&w).unwrap_or_else(|| panic!("no record (fail: {fail}):\n{}", rebased.all()));
        assert_eq!(
            rec["branches"]["mine"]["fixes"][0]["commit"],
            serde_json::json!(fix),
            "{fail}"
        );
        fs::create_dir_all(mended.parent().unwrap()).unwrap();
        fs::write(&mended, "").unwrap();
        upstream_moves(&mut w, &[("up2.txt", "up\n")]);
        let again = run(&mut w, &["rebase", "--in-worktree", "--push"]);
        code(&again, 0);
        has(&again.err, "debaser: holding back mine: ");
        assert_eq!(on_fork(&w, "mine"), "", "SC-003 (fail: {fail})");
    }
}

/// A stopped rebase run skipped past a held branch with `--skip-branch`
/// still names its fixes to review.
#[test]
fn skipping_a_held_branch_at_a_stop_still_names_its_fixes() {
    let (mut w, _) = after_held_build();
    let fix = tip_of(&w, "mine");
    configure_own(&w, &["mine", "other"], Extra::default());
    upstream_moves(&mut w, &[("mine.txt", "theirs\n")]);
    let stopped = run(&mut w, &["rebase"]);
    assert_ne!(stopped.code, 0, "{}", stopped.all());
    let skipped = run(&mut w, &["rebase", "--skip-branch"]);
    code(&skipped, 0);
    has(&skipped.out, "mine: skipped");
    has(
        &skipped.out,
        "  agent fixes to review:\n    mine: not pushed until you accept the agent's fixes\n",
    );
    has(&skipped.out, &format!("        git show {}\n", short(&w, &fix)));
    assert_eq!(on_fork(&w, "mine"), "", "SC-003");
}

/// A held branch taken off the patch list keeps its entry, so it is held
/// again once it is back on the list.
#[test]
fn a_held_branch_off_the_list_for_a_while_keeps_its_entry() {
    let (mut w, _) = after_held_build();
    let rec = record(&w).unwrap();
    configure_own(&w, &["other"], Extra::default());
    code(&run(&mut w, &["push"]), 0);
    assert_eq!(record(&w).unwrap(), rec);
    configure_own(&w, &["mine", "other"], Extra::default());
    let pushed = run(&mut w, &["push"]);
    code(&pushed, 0);
    has(
        &pushed.out,
        "  not pushed mine: the agent's fixes wait for your review\n",
    );
    assert_eq!(on_fork(&w, "mine"), "", "SC-003");
}

/// SC-003: a fix amended in the worktree while the checks ran, which then
/// fail with the worktree edited (so the branch is not put back), is the
/// agent's still: the record names the amended copy, and a later rebase
/// with a push holds the branch.
#[test]
fn a_fix_amended_during_failing_checks_in_a_worktree_stays_held() {
    let (mut w, mended, tree) = worktree_world(
        "echo y >> mine.txt; git commit -q -a --amend --no-edit; echo z >> mine.txt",
        true,
    );
    let rebased = run(&mut w, &["rebase", "--in-worktree"]);
    code(&rebased, 0);
    has(&rebased.out, "mine: not rebased: ");
    let amended = tip_of(&w, "mine");
    // The record names the fix by its subject and author time, which the
    // amended copy keeps.
    let rec = record(&w).unwrap_or_else(|| panic!("no record:\n{}", rebased.all()));
    let fix = &rec["branches"]["mine"]["fixes"][0];
    let kept = git(&w, &w.clone, &["log", "-1", "--format=%s%n%at", &amended]);
    assert_eq!(
        format!("{}\n{}", fix["subject"].as_str().unwrap(), fix["authored"]),
        kept
    );
    has(&rebased.out, &format!("        git show {}\n", short(&w, &amended)));
    // The user commits the edit, the checks are mended, upstream moves on.
    git(&w, &tree, &["commit", "-q", "-a", "-m", "user"]);
    fs::create_dir_all(mended.parent().unwrap()).unwrap();
    fs::write(&mended, "").unwrap();
    upstream_moves(&mut w, &[("up2.txt", "up\n")]);
    let again = run(&mut w, &["rebase", "--in-worktree", "--push"]);
    code(&again, 0);
    has(&again.err, "debaser: holding back mine: ");
    assert_eq!(on_fork(&w, "mine"), "", "SC-003");
}
