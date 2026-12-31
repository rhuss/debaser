//! Port of `tests/integration/rebase.test.ts` (see main.rs).
//!
//! Where the TypeScript test answered questions with `ask`, these run on a
//! terminal (`With::answers`), so stdout and stderr arrive merged in `out`.

use std::collections::BTreeSet;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use debaser::core::runstate::RebaseOutcome;
use regex_lite::Regex;
use serde_json::{Value, json};

use crate::common::*;

fn short(sha: &str) -> &str {
    &sha[..7]
}

/// Panics with the whole text unless `hay` contains `needle`.
#[track_caller]
fn has(hay: &str, needle: &str) {
    assert!(hay.contains(needle), "{needle:?} not in:\n{hay}");
}

/// Panics with the whole text if `hay` contains `needle`.
#[track_caller]
fn lacks(hay: &str, needle: &str) {
    assert!(!hay.contains(needle), "{needle:?} in:\n{hay}");
}

/// Panics with the whole text unless `pattern` matches `hay`.
#[track_caller]
fn matches(hay: &str, pattern: &str) {
    assert!(Regex::new(pattern).unwrap().is_match(hay), "/{pattern}/ not in:\n{hay}");
}

#[track_caller]
fn code(r: &Run, code: i32) {
    assert_eq!(r.code, code, "{}", r.all());
}

/// `base.txt` with its middle line set to `word`, as a file list.
fn base(word: &str) -> [(&'static str, String); 1] {
    [("base.txt", conflicting_line(word))]
}

fn files<'a>(f: &'a [(&'static str, String)]) -> Vec<(&'static str, &'a str)> {
    f.iter().map(|(p, t)| (*p, t.as_str())).collect()
}

/// An own branch whose `base.txt` says `word`.
fn base_branch(w: &mut World, name: &str, word: &str) -> String {
    branch(w, name, &files(&base(word)))
}

/// Upstream moves with `base.txt` saying `word`.
fn upstream_base(w: &mut World, word: &str) -> String {
    upstream_moves(w, &files(&base(word)))
}

fn tip_of(w: &World, rev: &str) -> String {
    tip(w, rev).unwrap_or_else(|| panic!("no {rev}"))
}

fn commits(w: &World) -> Vec<String> {
    stamped(w).into_iter().map(|s| s.commit).collect()
}

/// The patch list's `harness` with `h` as its command and `more` keys.
fn with_harness(h: &Harness, more: Value) -> Extra {
    Extra::list(json!({ "harness": h.config(more) }))
}

/// The worktree a rebase stop names.
#[track_caller]
fn stopped_tree(out: &str) -> PathBuf {
    let re = Regex::new(r"(?m)^  Worktree +(\S+)").unwrap();
    let caps = re.captures(out).unwrap_or_else(|| panic!("no worktree in:\n{out}"));
    PathBuf::from(&caps[1])
}

/// The rebase worktrees left in the debaser directory's `work`.
fn rebase_dirs(w: &World) -> Vec<String> {
    fs::read_dir(dir_of(w).join("work"))
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with("rebase-"))
        .collect()
}

/// A test that fails while mine.txt still says "old" and upstream's up.txt is there.
fn clashes_with_upstream() -> StubRecipe {
    with_step(
        "test",
        &[
            "sh",
            "-c",
            "echo 'both files'; ! { test -f up.txt && grep -q old mine.txt; }",
        ],
    )
}

/// The stub recipe with the test step running `script` with `sh -c`.
fn test_step(script: &str) -> StubRecipe {
    with_step("test", &["sh", "-c", script])
}

/// A harness script that counts its calls in `calls` and then runs `then`.
fn counting(calls: &Path, then: &str) -> String {
    let calls = text(calls);
    format!("n=$(cat \"{calls}\" 2>/dev/null || echo 0); n=$((n+1)); echo $n > \"{calls}\"\n{then}")
}

#[test]
fn build_rebases_own_branches_behind_upstream_conflicting_or_not_and_merges_the_rebased_tips() {
    let mut w = world();
    let clean = branch(&mut w, "clean", &[("clean.txt", "clean\n")]);
    let stale = base_branch(&mut w, "stale", "STALE");
    upstream_base(&mut w, "UPSTREAM");
    let h = stub_harness(&w, take_theirs());
    configure_own(&w, &["clean", "stale"], with_harness(&h, json!({})));
    let result = run(&mut w, &["build"]);
    code(&result, 0);
    for name in ["clean", "stale"] {
        assert!(!behind_upstream(&w, name), "{name}");
    }
    assert_eq!(
        [backup_of(&w, "clean"), backup_of(&w, "stale")],
        [Some(clean), Some(stale.clone())]
    );
    assert_eq!(commits(&w), [tip_of(&w, "clean"), tip_of(&w, "stale")]);
    has(
        &result.out,
        &format!(
            "rebased stale: {} to {} (harness)",
            short(&stale),
            short(&tip_of(&w, "stale"))
        ),
    );
    has(
        &result.out,
        "undo: git branch -f stale refs/debaser/rebase-backup/stale",
    );
    let report = read(latest(&w).join("report.md"));
    has(&report, "undo: git branch -f stale refs/debaser/rebase-backup/stale");
    // Spec 013, FR-008: a branch waiting for a push points to `debaser push <b>`.
    has(&result.out, "  push: debaser push clean\n");
    lacks(&result.out, "git push --force-with-lease=");
    has(&report, "## Rebased branches");
}

#[test]
fn the_rebase_mode_comes_from_the_config_rebase_overrides_it_and_conflicting_leaves_clean_branches() {
    let mut w = world();
    let clean = branch(&mut w, "clean", &[("clean.txt", "clean\n")]);
    let stale = base_branch(&mut w, "stale", "STALE");
    upstream_base(&mut w, "UPSTREAM");
    let h = stub_harness(&w, take_theirs());
    configure_own(
        &w,
        &["clean", "stale"],
        Extra::list(json!({ "rebase": "off", "harness": { "command": h.command() } })),
    );
    code(&run(&mut w, &["build"]), 0);
    assert_eq!([tip(&w, "clean"), tip(&w, "stale")], [Some(clean.clone()), Some(stale)]);
    let invalid = run(&mut w, &["rebase", "--rebase=sometimes"]);
    code(&invalid, 1);
    has(&invalid.err, "--rebase must be one of all, conflicting, off");
    assert!(state(&w).is_none());
    code(&run(&mut w, &["build", "--rebase=conflicting"]), 0);
    assert_eq!(tip(&w, "clean"), Some(clean.clone()));
    assert!(!behind_upstream(&w, "stale"));
    assert_eq!(commits(&w), [clean, tip_of(&w, "stale")]);
}

#[test]
fn other_peoples_branches_and_prs_are_never_rebased_and_keep_their_rebase_handoffs() {
    let mut w = world();
    fork_branch(&mut w, "other/widget", "topic", &files(&base("TOPIC")));
    pull_request(&mut w, "acme/widget", 7, &files(&base("PR")));
    stub_gh(
        &mut w,
        vec![("acme/widget#7", pr_from("theirs", "other/widget:feature"))],
    );
    // A branch of the same name on the user's fork, behind upstream: ownership must not come from the name.
    let mine = branch(&mut w, "feature", &[("mine.txt", "mine\n")]);
    git(&w, &w.clone, &["push", "-q", "origin", "feature"]);
    upstream_base(&mut w, "UPSTREAM");
    let h = stub_harness(&w, take_theirs());
    configure_own(&w, &["other/widget:topic", "#7"], with_harness(&h, json!({})));
    let result = run(&mut w, &["build"]);
    code(&result, 0);
    lacks(&result.out, "rebased acme/widget#7");
    assert_eq!(git(&w, &w.clone, &["for-each-ref", "refs/debaser/rebase-backup"]), "");
    assert_eq!([tip_of(&w, "feature"), on_fork(&w, "feature")], [mine.clone(), mine]);
    let files = handoffs(&w);
    assert_eq!(files.len(), 2, "{files:?}");
    for file in files {
        has(&read(latest(&w).join("handoffs").join(file)), "- Kind: rebase\n");
    }
}

#[test]
fn an_own_prs_head_branch_is_rebased_into_a_new_local_branch_and_pushed_to_the_fork_without_gh_it_is_not() {
    let mut w = world();
    let old = own_pull_request(&mut w, 5, "feature", &[("feature.txt", "f\n")]);
    stub_gh(&mut w, vec![("acme/widget#5", pr_from("feature", "me/widget:feature"))]);
    upstream_moves(&mut w, &[("up.txt", "up\n")]);
    configure_own(&w, &["#5"], Extra::default());
    let result = run(&mut w, &["build", "--push"]);
    code(&result, 0);
    assert!(!behind_upstream(&w, "feature"));
    assert_eq!(on_fork(&w, "feature"), tip_of(&w, "feature"));
    assert_eq!(backup_of(&w, "feature"), None);
    has(&result.out, "pushed feature to origin");
    // What was pushed is what origin has: status doesn't take the old tip for a divergence.
    let status = run(&mut w, &["status"]);
    matches(&status.out, r"acme/widget#5 +✓ clean +✓ up to date");

    let mut u = world();
    let unchanged = own_pull_request(&mut u, 5, "feature", &[("feature.txt", "f\n")]);
    no_gh(&mut u);
    upstream_moves(&mut u, &[("up.txt", "up\n")]);
    configure_own(&u, &["#5"], Extra::default());
    let without = run(&mut u, &["rebase"]);
    code(&without, 0);
    has(
        &without.out,
        "gh could not tell whose branch acme/widget#5 is from (is gh installed and signed in?)",
    );
    assert_eq!(git(&u, &u.clone, &["branch", "--list", "feature"]), "");
    assert_eq!(on_fork(&u, "feature"), unchanged);
    assert_ne!(on_fork(&w, "feature"), old);
}

#[test]
fn a_rebased_branch_whose_tests_fail_alone_keeps_its_old_tip_and_gets_a_rebase_checks_handoff() {
    let mut w = world();
    let old = branch(&mut w, "mine", &[("mine.txt", "old\n")]);
    upstream_moves(&mut w, &[("up.txt", "up\n")]);
    configure_own(&w, &["mine"], Extra::recipe(clashes_with_upstream()));
    let result = run(&mut w, &["rebase"]);
    code(&result, 0);
    assert_eq!(tip(&w, "mine"), Some(old));
    assert_eq!(backup_of(&w, "mine"), None);
    has(&result.out, "mine: not rebased: test fails on the rebased branch");
    has(
        &result.err,
        "test failed on mine; running what failed once more in case it is flaky",
    );
    assert_eq!(handoffs(&w), ["mine.md"]);
    let handoff = read(latest(&w).join("handoffs/mine.md"));
    has(&handoff, "- Kind: rebase-checks\n");
    has(&handoff, "(test) fails on mine alone");
    has(&handoff, "both files");
}

#[test]
fn the_harness_adapts_a_rebased_branch_whose_checks_fail_as_a_fix_commit_to_review_before_pushing() {
    let mut w = world();
    branch(&mut w, "mine", &[("mine.txt", "old\n")]);
    upstream_moves(&mut w, &[("up.txt", "up\n")]);
    let h = stub_harness(&w, "cp \"$1\" \"$(dirname \"$0\")/prompt-file\"; echo new > mine.txt");
    configure_own(
        &w,
        &["mine"],
        Extra {
            list: json!({ "harness": { "command": h.command() } }),
            ..Extra::recipe(clashes_with_upstream())
        },
    );
    let result = run(&mut w, &["rebase"]);
    code(&result, 0);
    assert_eq!(h.calls(), 1);
    let prompt = read(h.bin.join("prompt-file"));
    has(&prompt, "- Branch: mine");
    has(&prompt, "- Check: test");
    has(&prompt, "both files");
    // The branch moved onto upstream, with the fix on top.
    assert!(!behind_upstream(&w, "mine"));
    matches(
        &git(
            &w,
            &w.clone,
            &["log", "-1", "--format=%s%n%(trailers:key=Fixed-By,valueonly)", "mine"],
        ),
        r"^fix: pass test on upstream [0-9a-f]{7}\nharness",
    );
    assert_eq!(git(&w, &w.clone, &["show", "mine:mine.txt"]), "new");
    let fix = tip_of(&w, "mine");
    has(
        &result.out,
        &format!("the agent fixed its checks in {}, held for your review", short(&fix)),
    );
    has(
        &read(latest(&w).join("report.md")),
        "mine test rebased-branch fix try 1: accepted",
    );
    // The fix is shown before the push question.
    let mut v = world();
    branch(&mut v, "mine", &[("mine.txt", "old\n")]);
    upstream_moves(&mut v, &[("up.txt", "up\n")]);
    let hv = stub_harness(&v, "echo new > mine.txt");
    configure_own(
        &v,
        &["mine"],
        Extra {
            list: json!({ "harness": { "command": hv.command() } }),
            ..Extra::recipe(clashes_with_upstream())
        },
    );
    // Spec 013, FR-012: the branch is held back for review of its fix, with
    // the line that says so; nothing else waits, so nothing is asked.
    let pushed = run_with(&mut v, With::answers(&["n"]), &["rebase"]);
    code(&pushed, 0);
    let tip = tip_of(&v, "mine");
    let fix = short(&tip);
    has(
        &pushed.out,
        &format!("holding back mine: the agent fixed its checks in {fix}; review them first (git show {fix})"),
    );
    lacks(&pushed.out, "? [y/N]");
    lacks(&pushed.out, "  push: debaser push mine");
    has(
        &pushed.out,
        "  agent fixes to review:\n    mine: not pushed until you accept the agent's fixes\n",
    );
}

#[test]
fn a_harness_that_cant_fix_a_rebased_branchs_checks_leaves_it_at_its_old_tip_after_its_tries() {
    let mut w = world();
    let old = branch(&mut w, "mine", &[("mine.txt", "old\n")]);
    upstream_moves(&mut w, &[("up.txt", "up\n")]);
    let h = stub_harness(&w, "true");
    configure_own(
        &w,
        &["mine"],
        Extra {
            list: json!({ "harness": h.config(json!({ "attempts": 2 })) }),
            ..Extra::recipe(clashes_with_upstream())
        },
    );
    let result = run(&mut w, &["rebase"]);
    code(&result, 0);
    assert_eq!(h.calls(), 2);
    assert_eq!(tip(&w, "mine"), Some(old));
    has(
        &result.out,
        "mine: not rebased: test fails on the rebased branch; the harness could not fix it in 2 tries",
    );
}

#[test]
fn a_rebased_branch_whose_check_passes_only_when_run_again_moves_with_a_flaky_warning() {
    let mut w = world();
    branch(&mut w, "mine", &[("mine.txt", "mine\n")]);
    upstream_moves(&mut w, &[("up.txt", "up\n")]);
    let tried = text(&fresh(&w, "flaky").join("tried"));
    configure_own(
        &w,
        &["mine"],
        Extra::recipe(test_step(&format!(
            "test -f \"{tried}\" || {{ touch \"{tried}\"; false; }}"
        ))),
    );
    let result = run(&mut w, &["rebase"]);
    code(&result, 0);
    assert!(!behind_upstream(&w, "mine"));
    has(
        &result.out,
        "test failed once and passed when run again, it may be flaky",
    );
    has(&read(latest(&w).join("report.md")), "mine-test-flaky.log");
}

#[test]
fn only_test_files_inside_the_tree_narrow_the_rerun_of_a_rebased_branch() {
    for (printed, rerun) in [
        ("src/a.test.ts", "src/a.test.ts"),
        ("--preload=/x.test.ts", ""),
        ("/x.test.ts", ""),
        ("../x.test.ts", ""),
    ] {
        let mut w = world();
        branch(&mut w, "mine", &[("mine.txt", "mine\n")]);
        upstream_moves(&mut w, &[("up.txt", "up\n")]);
        let tried = text(&fresh(&w, "names").join("tried"));
        let mut recipe = test_step(&format!(
            "[ -e \"{tried}\" ] && {{ echo \"$*\" > \"{tried}\"; exit; }}; touch \"{tried}\"; \
             echo '{printed}:'; echo '(fail) x [1.00ms]'; exit 1"
        ));
        let step = recipe.steps.iter_mut().find(|s| s.name == "test").unwrap();
        step.parser = Some("bun-test".into());
        step.run.extend(["sh".into(), "{tests}".into()]);
        configure_own(&w, &["mine"], Extra::recipe(recipe));
        let result = run(&mut w, &["rebase"]);
        code(&result, 0);
        assert_eq!(read(&tried).trim(), rerun, "{printed}");
    }
}

#[test]
fn inside_build_an_unresolved_rebase_conflict_keeps_the_old_tip_and_the_run_goes_on_to_merge_it() {
    let mut w = world();
    let old = base_branch(&mut w, "stale", "STALE");
    upstream_base(&mut w, "UPSTREAM");
    configure_own(&w, &["stale"], Extra::default());
    let result = run(&mut w, &["build"]);
    code(&result, 2);
    has(&result.out, "merge conflict in stale");
    assert_eq!(tip(&w, "stale"), Some(old.clone()));
    let st = state(&w).expect("a stopped run");
    let rebased = st.rebased.as_deref().unwrap_or_default();
    assert_eq!(
        rebased.iter().find(|r| r.patch == "stale").map(|r| r.outcome),
        Some(RebaseOutcome::Failed)
    );
    assert_eq!(
        st.plan
            .iter()
            .find(|p| p.display == "stale")
            .and_then(|p| p.commit.clone()),
        Some(old)
    );
    has(&read(latest(&w).join("handoffs/stale.md")), "- Kind: rebase\n");
    assert_eq!(rebase_dirs(&w), Vec::<String>::new());

    // With a harness that keeps failing, the build still goes on with the old tip.
    let mut u = world();
    let kept = base_branch(&mut u, "stale", "STALE");
    upstream_base(&mut u, "UPSTREAM");
    let h = stub_harness(&u, "echo junk > junk.txt");
    configure_own(&u, &["stale"], with_harness(&h, json!({ "attempts": 1 })));
    let done = run(&mut u, &["build"]);
    code(&done, 5);
    has(&done.out, "the harness could not resolve the conflict in stale");
    assert_eq!(tip(&u, "stale"), Some(kept));
    let st = state(&u).expect("a stopped run");
    assert_eq!(
        st.rebased
            .as_deref()
            .unwrap_or_default()
            .iter()
            .find(|r| r.patch == "stale")
            .map(|r| r.outcome),
        Some(RebaseOutcome::Failed)
    );
}

#[test]
fn the_rebase_command_stops_at_a_conflict_it_cant_resolve_continue_skip_branch_and_rollback_end_it() {
    let mut w = world();
    let first = base_branch(&mut w, "first", "FIRST");
    let second = base_branch(&mut w, "second", "SECOND");
    upstream_base(&mut w, "UPSTREAM");
    configure_own(&w, &["first", "second"], Extra::default());
    let stopped = run(&mut w, &["rebase"]);
    code(&stopped, 2);
    matches(&stopped.out, r"rebase conflict in first at [0-9a-f]{7} first: change");
    has(&stopped.out, "  Conflicts    base.txt\n");
    let tree = stopped_tree(&stopped.out);
    let refused = run(&mut w, &["build"]);
    code(&refused, 1);
    has(&refused.err, "a run is stopped or in progress");
    write(&tree, &files(&base("UPSTREAM FIRST")));
    git(&w, &tree, &["add", "base.txt"]);
    // An edit after `git add` is not a resolution to skip past: the run stops again, the commit kept.
    write(&tree, &files(&base("UPSTREAM FIRST, EDITED")));
    let unstaged = run(&mut w, &["continue"]);
    code(&unstaged, 2);
    has(&unstaged.out, "problem: ");
    assert_eq!(tip(&w, "first"), Some(first));
    git(&w, &tree, &["add", "base.txt"]);
    let next = run(&mut w, &["continue"]);
    code(&next, 2);
    lacks(&next.out, "git push");
    assert!(!behind_upstream(&w, "first"));
    assert_eq!(
        git(&w, &w.clone, &["show", "first:base.txt"]),
        "one\nUPSTREAM FIRST, EDITED\nthree"
    );
    let skipped = run(&mut w, &["rebase", "--skip-branch"]);
    code(&skipped, 0);
    has(&skipped.out, "second: skipped");
    assert_eq!(tip(&w, "second"), Some(second.clone()));
    assert!(state(&w).is_none());

    code(&run(&mut w, &["rebase"]), 2);
    let undone = run(&mut w, &["rollback"]);
    code(&undone, 0);
    has(&undone.out, "first: rebased earlier, push pending");
    assert!(state(&w).is_none());
    assert_eq!(tip(&w, "second"), Some(second));
    assert_eq!(rebase_dirs(&w), Vec::<String>::new());

    // A harness that can't resolve it stops with 5.
    let h = stub_harness(&w, "true");
    configure_own(&w, &["second"], with_harness(&h, json!({ "attempts": 1 })));
    let exhausted = run(&mut w, &["rebase"]);
    code(&exhausted, 5);
    has(
        &exhausted.out,
        "the harness could not resolve the rebase conflict in second",
    );
    code(&run(&mut w, &["rollback"]), 0);
}

/// Spec 007: a rebase stop whose harness is not logged in names the cause
/// once, keeps the harness's fix for the next run (continue needs the files
/// resolved, it doesn't ask the harness again), and its card shows the try's
/// short name.
#[test]
fn a_rebase_harness_that_is_not_logged_in_says_so_once_and_continue_needs_the_files() {
    let body = "echo 'Not logged in · Please run /login' >&2; exit 1";
    let setup = |w: &mut World| -> Harness {
        base_branch(w, "first", "FIRST");
        upstream_base(w, "UPSTREAM");
        let h = stub_harness(w, body);
        configure_own(
            w,
            &["first"],
            with_harness(&h, json!({ "kind": "claude", "attempts": 2 })),
        );
        h
    };
    let mut w = world();
    let h = setup(&mut w);
    let stopped = run(&mut w, &["rebase"]);
    code(&stopped, 5);
    let cmd = h.path.display().to_string();
    matches(
        &stopped.out,
        r"^debaser stopped: the harness could not resolve the rebase conflict in first at [0-9a-f]{7} first: change\n",
    );
    has(
        &stopped.out,
        &format!("\n  {cmd} is not logged in. It said: Not logged in · Please run /login\n"),
    );
    assert_eq!(stopped.out.matches("Please run /login").count(), 1, "{}", stopped.out);
    lacks(&stopped.out, "To fix it:");
    has(
        &stopped.out,
        "  Resolve the conflicts in the worktree, git add the files, then:\n    debaser continue\n",
    );
    has(&stopped.out, "  Fix the harness for the next run:\n");
    has(&stopped.out, &format!("    {cmd} auth status  "));
    has(
        &stopped.out,
        "  Or skip this branch:\n    debaser continue --skip-branch\n",
    );
    matches(
        &stopped.out,
        r"(?m)^  Harness log  \S+/prompts/01-rebase-conflict\.log$",
    );
    code(&run(&mut w, &["rollback"]), 0);

    let mut v = world();
    setup(&mut v);
    let live = run_with(&mut v, With::live(), &["rebase"]);
    code(&live, 5);
    let shown = unpainted(&live.out);
    let card = &shown[shown.rfind("✗ stopped after").expect("the stop card")..];
    has(card, "try 1 ✗ not logged in");
    assert_eq!(card.matches("Please run /login").count(), 1, "{card}");
    code(&run(&mut v, &["rollback"]), 0);
}

/// An own branch `mine` pushed to the fork, then upstream moves.
fn pushed_mine() -> (World, String) {
    let mut w = world();
    let old = branch(&mut w, "mine", &[("mine.txt", "mine\n")]);
    git(&w, &w.clone, &["push", "-q", "origin", "mine"]);
    upstream_moves(&mut w, &[("up.txt", "up\n")]);
    configure_own(&w, &["mine"], Extra::default());
    (w, old)
}

/// The TypeScript test moved the fork's copy in the answer to the question;
/// a terminal run can't run code there, so a pre-push hook in the clone moves
/// it right before debaser's push, after git read the lease.
#[test]
fn rebased_branches_are_pushed_with_a_lease_after_a_yes_or_with_push_and_a_moved_remote_copy_is_kept() {
    let (mut yes, _) = pushed_mine();
    let accepted = run_with(&mut yes, With::answers(&["y"]), &["rebase"]);
    code(&accepted, 0);
    assert_eq!(
        accepted
            .out
            .matches("Force-push 1 rebased branch to origin (mine)? [y/N] ")
            .count(),
        1,
        "{}",
        accepted.out
    );
    assert_eq!(accepted.out.matches("? [y/N]").count(), 1, "{}", accepted.out);
    assert_eq!(on_fork(&yes, "mine"), tip_of(&yes, "mine"));
    assert_eq!(backup_of(&yes, "mine"), None);

    let (mut forced, _) = pushed_mine();
    code(&run(&mut forced, &["rebase", "--push"]), 0);
    assert_eq!(on_fork(&forced, "mine"), tip_of(&forced, "mine"));

    let (mut declined, old) = pushed_mine();
    let no = run_with(&mut declined, With::answers(&["n"]), &["rebase"]);
    code(&no, 0);
    assert_eq!(on_fork(&declined, "mine"), old);
    // Spec 013, FR-008: the branch waits for `debaser push mine`.
    has(&no.out, "  push: debaser push mine\n");
    assert!(!old.is_empty());

    let (mut raced, old) = pushed_mine();
    let elsewhere = git(&raced, &raced.seed, &["rev-parse", "main"]);
    let hook = raced.clone.join(".git/hooks/pre-push");
    fs::create_dir_all(hook.parent().unwrap()).unwrap();
    fs::write(
        &hook,
        format!(
            "#!/bin/sh\nunset GIT_DIR GIT_WORK_TREE GIT_INDEX_FILE GIT_COMMON_DIR\ngit -C \"{}\" push -q -f \"{}\" main:refs/heads/mine\n",
            text(&raced.seed),
            text(&fork(&raced))
        ),
    )
    .unwrap();
    fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
    let refused = run_with(&mut raced, With::answers(&["y"]), &["rebase"]);
    code(&refused, 1);
    has(&refused.out, "push of mine refused");
    has(&refused.out, "  retry: debaser push mine\n");
    assert!(latest(&raced).join("rebase/mine-push.log").exists());
    assert_eq!(on_fork(&raced, "mine"), elsewhere);
    assert_eq!(backup_of(&raced, "mine"), Some(old));
    // A finished rebase run whose push was refused is "failed" in both outputs.
    has(
        &read(latest(&raced).join("report.md")),
        "Result: failed (exit 1): a push of a rebased branch was refused",
    );
    let result: Value = serde_json::from_str(&read(latest(&raced).join("result.json"))).unwrap();
    assert_eq!(result["result"]["outcome"], "failed");
}

#[test]
fn own_branches_checked_out_diverged_or_already_upstream_are_left_alone_and_so_is_everything_without_a_fork() {
    let mut w = world();
    let busy = branch(&mut w, "busy", &[("busy.txt", "busy\n")]);
    let split = branch(&mut w, "split", &[("split.txt", "split\n")]);
    let landed = branch(&mut w, "landed", &[("landed.txt", "landed\n")]);
    checked_out(&w, "busy");
    let fork = text(&fork(&w));
    git(&w, &w.clone, &["push", "-q", "origin", "split"]);
    git(&w, &w.seed, &["fetch", "-q", &fork, "split"]);
    git(&w, &w.seed, &["checkout", "-q", "--detach", "FETCH_HEAD"]);
    commit(&w, &w.seed, &[("remote.txt", "r\n")], "remote change");
    git(&w, &w.seed, &["push", "-q", &fork, "HEAD:refs/heads/split"]);
    git(&w, &w.seed, &["checkout", "-q", "main"]);
    git(&w, &w.clone, &["checkout", "-q", "split"]);
    let local = commit(&w, &w.clone, &[("local.txt", "l\n")], "local change");
    git(&w, &w.clone, &["checkout", "-q", "main"]);
    upstream_moves(&mut w, &[("landed.txt", "landed\n")]);
    configure_own(&w, &["busy", "split", "landed"], Extra::default());
    let result = run(&mut w, &["rebase"]);
    code(&result, 0);
    assert_eq!(
        [tip_of(&w, "busy"), tip_of(&w, "split"), tip_of(&w, "landed")],
        [busy, local.clone(), landed]
    );
    has(&result.out, "busy: skipped: checked out in ");
    has(
        &result.out,
        "split: skipped: the local branch and origin/split have diverged",
    );
    has(
        &result.out,
        "landed: skipped: no commits left on top of upstream; remove the patch",
    );
    assert_ne!(split, local);

    let mut u = world();
    let mine = branch(&mut u, "mine", &[("mine.txt", "mine\n")]);
    let upstream = text(&u.upstream);
    git(&u, &u.clone, &["remote", "set-url", "origin", &upstream]);
    upstream_moves(&mut u, &[("up.txt", "up\n")]);
    configure_own(&u, &["mine"], Extra::default());
    let off = run(&mut u, &["rebase"]);
    code(&off, 0);
    has(
        &off.out,
        "rebasing is off: origin is upstream itself, so there is no fork to push to",
    );
    assert_eq!(tip(&u, "mine"), Some(mine));
}

#[test]
fn rebase_in_worktree_rebases_a_checked_out_branch_in_its_own_worktree_or_skips_a_dirty_one() {
    let mut w = world();
    let busy = base_branch(&mut w, "busy", "BUSY");
    let dirty = branch(&mut w, "dirty", &[("dirty.txt", "dirty\n")]);
    let busy_tree = checked_out(&w, "busy");
    let dirty_tree = checked_out(&w, "dirty");
    write(&dirty_tree, &[("dirty.txt", "changed\n")]);
    git(&w, &dirty_tree, &["add", "--", "dirty.txt"]);
    upstream_base(&mut w, "UPSTREAM");
    let h = stub_harness(&w, take_theirs());
    configure_own(&w, &["busy", "dirty"], with_harness(&h, json!({})));
    let result = run(&mut w, &["rebase", "--in-worktree"]);
    code(&result, 0);
    assert!(!behind_upstream(&w, "busy"));
    assert_eq!(backup_of(&w, "busy"), Some(busy));
    // The worktree moved with its branch: in sync, clean, and the harness resolved the conflict there.
    assert_eq!(git(&w, &busy_tree, &["rev-parse", "HEAD"]), tip_of(&w, "busy"));
    assert_eq!(git(&w, &busy_tree, &["status", "--porcelain"]), "");
    matches(&result.out, r"rebased busy: [0-9a-f]{7} to [0-9a-f]{7} \(harness\)");
    // A worktree with uncommitted tracked changes is left completely alone.
    assert!(behind_upstream(&w, "dirty"));
    assert_eq!(tip(&w, "dirty"), Some(dirty));
    has(&result.out, "dirty: skipped: uncommitted changes in ");
}

#[test]
fn a_rejected_in_worktree_resolution_keeps_the_worktrees_untracked_files() {
    let mut w = world();
    base_branch(&mut w, "busy", "BUSY");
    let tree = checked_out(&w, "busy");
    upstream_base(&mut w, "UPSTREAM");
    let calls = fresh(&w, "calls").join("n");
    // Call 1 leaves the conflict unresolved after writing an untracked file; call 2 resolves it.
    let h = stub_harness(
        &w,
        &counting(
            &calls,
            &format!(
                "[ \"$n\" = 1 ] && echo precious > keep.txt\n[ \"$n\" = 2 ] && {}\nexit 0",
                take_theirs()
            ),
        ),
    );
    configure_own(&w, &["busy"], with_harness(&h, json!({})));
    let result = run(&mut w, &["rebase", "--in-worktree"]);
    code(&result, 0);
    assert_eq!(h.calls(), 2);
    assert!(!behind_upstream(&w, "busy"));
    assert_eq!(read(tree.join("keep.txt")), "precious\n");
    matches(&result.out, r"rebased busy: [0-9a-f]{7} to [0-9a-f]{7} \(harness\)");
}

#[test]
fn an_in_worktree_rebase_whose_checks_fail_puts_the_branch_back_where_it_was() {
    let mut w = world();
    let busy = branch(&mut w, "busy", &[("bad.txt", "BROKEN\n")]);
    let tree = checked_out(&w, "busy");
    upstream_moves(&mut w, &[("up.txt", "up\n")]);
    configure_own(&w, &["busy"], Extra::default());
    let result = run(&mut w, &["rebase", "--in-worktree"]);
    code(&result, 0);
    has(&result.out, "busy: not rebased: typecheck fails on the rebased branch");
    assert_eq!(tip(&w, "busy"), Some(busy.clone()));
    assert_eq!(git(&w, &tree, &["rev-parse", "HEAD"]), busy);
    assert_eq!(git(&w, &tree, &["status", "--porcelain"]), "");
    // The backup was kept from the rebase's start; after the restore it names
    // the tip the branch is back at, harmless until the branch is pushed.
    assert_eq!(backup_of(&w, "busy"), Some(busy));
}

#[test]
fn an_in_worktree_rebase_records_its_backup_before_the_rebase_moves_the_branch() {
    let mut w = world();
    let busy = branch(&mut w, "busy", &[("busy.txt", "busy\n")]);
    checked_out(&w, "busy");
    upstream_moves(&mut w, &[("up.txt", "up\n")]);
    let seen = text(&fresh(&w, "backup").join("at-check.txt"));
    // The test step runs in the worktree after the rebase moved the branch; the
    // backup must already be there, so an interruption during the checks undoes.
    configure_own(
        &w,
        &["busy"],
        Extra::recipe(test_step(&format!(
            "git rev-parse refs/debaser/rebase-backup/busy > \"{seen}\" 2>/dev/null || echo none > \"{seen}\""
        ))),
    );
    let result = run(&mut w, &["rebase", "--in-worktree"]);
    code(&result, 0);
    matches(&result.out, r"rebased busy: [0-9a-f]{7} to [0-9a-f]{7}");
    assert_eq!(read(&seen), format!("{busy}\n"));
}

#[test]
fn an_in_worktree_rebase_whose_checks_approve_an_edit_made_while_they_ran_stays_unchecked() {
    let mut w = world();
    let busy = branch(&mut w, "busy", &[("busy.txt", "busy\n")]);
    let tree = checked_out(&w, "busy");
    upstream_moves(&mut w, &[("up.txt", "up\n")]);
    // The test step plays the user editing the worktree while the checks run:
    // a passing check on the edited files must not record `to` as checked.
    configure_own(&w, &["busy"], Extra::recipe(test_step("echo edited >> busy.txt")));
    let result = run(&mut w, &["rebase", "--in-worktree"]);
    code(&result, 0);
    assert!(!behind_upstream(&w, "busy"));
    has(&result.out, "busy: skipped: ");
    has(
        &result.out,
        "changed during the checks; busy keeps its rebased tip, unchecked",
    );
    // The worktree keeps its edit and the rebased tip; nothing is pushed.
    assert_eq!(read(tree.join("busy.txt")), "busy\nedited\n");
    assert_eq!(git(&w, &tree, &["rev-parse", "HEAD"]), tip_of(&w, "busy"));
    assert_eq!(backup_of(&w, "busy"), Some(busy));
    assert_eq!(on_fork(&w, "busy"), "");
}

#[test]
fn an_in_worktree_rebase_whose_checks_approve_a_commit_made_while_they_ran_stays_unchecked() {
    let mut w = world();
    branch(&mut w, "busy", &[("busy.txt", "busy\n")]);
    let tree = checked_out(&w, "busy");
    upstream_moves(&mut w, &[("up.txt", "up\n")]);
    let committed = text(&fresh(&w, "commit").join("done"));
    configure_own(
        &w,
        &["busy"],
        Extra::recipe(test_step(&format!(
            "if [ ! -f \"{committed}\" ]; then echo x > extra.txt; git add extra.txt; git commit -q -m meanwhile; touch \"{committed}\"; fi"
        ))),
    );
    let result = run(&mut w, &["rebase", "--in-worktree"]);
    code(&result, 0);
    has(&result.out, "busy: skipped: ");
    has(
        &result.out,
        "changed during the checks; busy keeps its rebased tip, unchecked",
    );
    // The branch moved with the worktree's commit, which is kept but unchecked.
    assert_eq!(git(&w, &tree, &["rev-parse", "HEAD"]), tip_of(&w, "busy"));
    assert_eq!(git(&w, &tree, &["status", "--porcelain"]), "");
    assert_eq!(git(&w, &w.clone, &["show", "busy:extra.txt"]), "x");
    assert_eq!(on_fork(&w, "busy"), "");
}

#[test]
fn rebase_in_worktree_leaves_checked_out_branches_alone_that_are_current_or_that_the_mode_skips() {
    let mut w = world();
    let clean = branch(&mut w, "clean", &[("clean.txt", "clean\n")]);
    checked_out(&w, "clean");
    upstream_moves(&mut w, &[("up.txt", "up\n")]);
    configure_own(&w, &["clean"], Extra::default());
    let skipped = run(&mut w, &["rebase", "--in-worktree", "--rebase=conflicting"]);
    code(&skipped, 0);
    assert_eq!(tip(&w, "clean"), Some(clean.clone()));
    assert_eq!(backup_of(&w, "clean"), None);
    // Rebased once, it is current: a second run doesn't rewrite it again.
    code(
        &run_with(&mut w, With::answers(&["n"]), &["rebase", "--in-worktree"]),
        0,
    );
    let rebased = tip_of(&w, "clean");
    assert_ne!(rebased, clean);
    let again = run_with(&mut w, With::answers(&["n"]), &["rebase", "--in-worktree"]);
    code(&again, 0);
    assert_eq!(tip(&w, "clean"), Some(rebased));
    lacks(&again.out, "rebased clean");
}

#[test]
fn rebase_in_worktree_rebases_a_checked_out_branch_with_a_pending_push_onto_the_newer_upstream() {
    let mut w = world();
    let busy = branch(&mut w, "busy", &[("busy.txt", "busy\n")]);
    git(&w, &w.clone, &["push", "-q", "origin", "busy"]);
    let tree = checked_out(&w, "busy");
    upstream_moves(&mut w, &[("up.txt", "up\n")]);
    configure_own(&w, &["busy"], Extra::default());
    // Rebased, push declined: the push is pending at the first upstream.
    code(
        &run_with(&mut w, With::answers(&["n"]), &["rebase", "--in-worktree"]),
        0,
    );
    let first = tip_of(&w, "busy");
    assert_ne!(first, busy);
    upstream_moves(&mut w, &[("later.txt", "later\n")]);
    let result = run(&mut w, &["rebase", "--in-worktree", "--push"]);
    code(&result, 0);
    matches(&result.out, r"rebased busy: [0-9a-f]{7} to [0-9a-f]{7}");
    lacks(&result.out, "busy: rebased earlier, push pending");
    assert!(!behind_upstream(&w, "busy"));
    assert_eq!(git(&w, &tree, &["rev-parse", "HEAD"]), tip_of(&w, "busy"));
    assert_eq!(on_fork(&w, "busy"), tip_of(&w, "busy"));
}

#[test]
fn a_rejected_in_worktree_resolution_after_an_earlier_commit_keeps_the_branch_attached_and_moves_it() {
    let mut w = world();
    branch(&mut w, "busy", &[("first.txt", "first\n")]);
    let tree = checked_out(&w, "busy");
    commit(&w, &tree, &files(&base("BUSY")), "conflicting change");
    upstream_base(&mut w, "UPSTREAM");
    let calls = fresh(&w, "calls").join("n");
    // Call 1 leaves the conflict unresolved, so the retry replays from the conflicting commit; call 2 resolves it.
    let h = stub_harness(
        &w,
        &counting(&calls, &format!("[ \"$n\" = 2 ] && {}\nexit 0", take_theirs())),
    );
    configure_own(&w, &["busy"], with_harness(&h, json!({})));
    let result = run_with(&mut w, With::answers(&["n"]), &["rebase", "--in-worktree"]);
    code(&result, 0);
    assert_eq!(h.calls(), 2);
    assert_eq!(git(&w, &tree, &["symbolic-ref", "HEAD"]), "refs/heads/busy");
    assert!(!behind_upstream(&w, "busy"));
    let busy = tip_of(&w, "busy");
    assert_eq!(git(&w, &tree, &["rev-parse", "HEAD"]), busy);
    has(&result.out, "  push: debaser push busy\n");
}

#[test]
fn an_in_worktree_rebase_skips_a_worktree_that_switched_branches_since_the_run_chose_it() {
    let mut w = world();
    branch(&mut w, "first", &[("first.txt", "first\n")]);
    let second = branch(&mut w, "second", &[("second.txt", "second\n")]);
    let other = branch(&mut w, "other", &[("other.txt", "other\n")]);
    checked_out(&w, "first");
    let second_tree = checked_out(&w, "second");
    upstream_moves(&mut w, &[("up.txt", "up\n")]);
    // While first is checked, the user switches second's worktree to another clean branch.
    configure_own(
        &w,
        &["first", "second"],
        Extra::recipe(test_step(&format!(
            "git -C \"{}\" checkout -q other 2>/dev/null || true",
            text(&second_tree)
        ))),
    );
    let result = run_with(&mut w, With::answers(&["n"]), &["rebase", "--in-worktree"]);
    code(&result, 0);
    assert!(!behind_upstream(&w, "first"));
    assert_eq!([tip_of(&w, "second"), tip_of(&w, "other")], [second.clone(), other]);
    assert_eq!(git(&w, &second_tree, &["symbolic-ref", "--short", "HEAD"]), "other");
    matches(
        &result.out,
        &format!(
            r"second: skipped: \S*/second-\d+/tree no longer has second at {} checked out",
            short(&second)
        ),
    );
}

/// A `rebase --in-worktree` run of `busy` left as an interruption during its
/// checks would leave it: the test step saves the run state and the tip under
/// check, which are put back after the run. (world, busy, tree, moved)
fn interrupted_in_worktree() -> (World, String, PathBuf, String) {
    let mut w = world();
    let busy = branch(&mut w, "busy", &[("busy.txt", "busy\n")]);
    let tree = checked_out(&w, "busy");
    upstream_moves(&mut w, &[("up.txt", "up\n")]);
    let saved = fresh(&w, "run");
    let checking = "refs/debaser/rebase-checking/busy";
    configure_own(
        &w,
        &["busy"],
        Extra::recipe(test_step(&format!(
            "cp \"{}\" \"{}/run.json\" && git rev-parse {checking} > \"{}/tip\"",
            text(&dir_of(&w).join("run.json")),
            text(&saved),
            text(&saved)
        ))),
    );
    code(
        &run_with(&mut w, With::answers(&["n"]), &["rebase", "--in-worktree"]),
        0,
    );
    let moved = tip_of(&w, "busy");
    assert_ne!(moved, busy);
    assert_eq!(read(saved.join("tip")), format!("{moved}\n"));
    fs::write(dir_of(&w).join("run.json"), read(saved.join("run.json"))).unwrap();
    git(&w, &w.clone, &["update-ref", checking, &moved]);
    (w, busy, tree, moved)
}

#[test]
fn rollback_of_a_rebase_run_interrupted_during_an_in_worktree_branchs_checks_puts_the_branch_back() {
    let (mut w, busy, tree, moved) = interrupted_in_worktree();
    let result = run(&mut w, &["rollback"]);
    code(&result, 0);
    matches(
        &result.out,
        &format!(
            r"put busy back at {} in \S*/busy-\d+/tree \(it was at {}, unchecked\)",
            short(&busy),
            short(&moved)
        ),
    );
    assert_eq!(tip(&w, "busy"), Some(busy.clone()));
    assert_eq!(git(&w, &tree, &["rev-parse", "HEAD"]), busy);
    assert!(state(&w).is_none());
    assert_eq!(tip(&w, "refs/debaser/rebase-checking/busy"), None);
}

#[test]
fn rollback_after_an_interrupted_in_worktree_rebase_keeps_commits_made_on_the_branch_since() {
    let (mut w, _, tree, _) = interrupted_in_worktree();
    let mine = commit(&w, &tree, &[("later.txt", "mine\n")], "my later commit");
    let result = run(&mut w, &["rollback"]);
    code(&result, 0);
    has(
        &result.out,
        "it moved since the interrupted rebase; its tip before the rebase is refs/debaser/rebase-backup/busy",
    );
    assert_eq!(tip(&w, "busy"), Some(mine.clone()));
    assert_eq!(git(&w, &tree, &["rev-parse", "HEAD"]), mine);
}

#[test]
fn an_in_worktree_check_that_fails_keeps_a_commit_made_in_the_worktree_during_the_checks() {
    let mut w = world();
    branch(&mut w, "busy", &[("busy.txt", "busy\n")]);
    let tree = checked_out(&w, "busy");
    upstream_moves(&mut w, &[("up.txt", "up\n")]);
    // The test step stands in for the user committing in the worktree, then fails.
    configure_own(
        &w,
        &["busy"],
        Extra::recipe(test_step(
            "echo mine > later.txt && git add later.txt && git -c user.name=t -c user.email=t@t commit -qm later && false",
        )),
    );
    let result = run_with(&mut w, With::answers(&["n"]), &["rebase", "--in-worktree"]);
    code(&result, 0);
    has(&result.out, "busy: not rebased: test fails on the rebased branch");
    assert_eq!(git(&w, &tree, &["log", "-1", "--format=%s", "busy"]), "later");
    assert_eq!(git(&w, &tree, &["rev-parse", "HEAD"]), tip_of(&w, "busy"));
}

#[test]
fn an_in_worktree_check_that_fails_keeps_uncommitted_edits_made_during_the_checks() {
    let mut w = world();
    let busy = branch(&mut w, "busy", &[("busy.txt", "busy\n")]);
    let tree = checked_out(&w, "busy");
    upstream_moves(&mut w, &[("up.txt", "up\n")]);
    // The test step stands in for the user editing a tracked file in the worktree, then fails.
    configure_own(
        &w,
        &["busy"],
        Extra::recipe(test_step("echo edited >> busy.txt && false")),
    );
    let result = run_with(&mut w, With::answers(&["n"]), &["rebase", "--in-worktree"]);
    code(&result, 0);
    let rebased = tip_of(&w, "busy");
    assert_ne!(rebased, busy);
    assert_eq!(read(tree.join("busy.txt")), "busy\nedited\nedited\n");
    // The worktree changed under the checks: its edits stay and the harness isn't asked.
    has(&result.out, "busy: not rebased: test fails on the rebased branch; ");
    has(
        &result.out,
        " changed during the checks; its edits are kept and the harness was not asked; ",
    );
    has(&result.out, &format!("busy stays at {} in ", short(&rebased)));
    has(
        &result.out,
        "which changed during the checks; its tip before the rebase is refs/debaser/rebase-backup/busy",
    );
}

#[test]
fn a_branch_named_by_two_patches_is_rebased_once_and_both_merge_its_new_tip() {
    let mut w = world();
    own_pull_request(&mut w, 5, "feature", &[("feature.txt", "f\n")]);
    git(&w, &w.clone, &["fetch", "-q", "origin"]);
    git(&w, &w.clone, &["branch", "-q", "feature", "origin/feature"]);
    stub_gh(&mut w, vec![("acme/widget#5", pr_from("feature", "me/widget:feature"))]);
    upstream_moves(&mut w, &[("up.txt", "up\n")]);
    configure_own(&w, &["feature", "#5"], Extra::default());
    let result = run_with(&mut w, With::answers(&["n"]), &["build"]);
    code(&result, 0);
    assert!(!behind_upstream(&w, "feature"));
    has(&result.out, "the same branch as feature, handled with it");
    let list = debaser::core::patchlist::load(&dir_of(&w))
        .unwrap()
        .expect("a patch list");
    let plan: Vec<String> = list
        .patches
        .iter()
        .map(|p| debaser::plugins::sources::parse::display(&p.source))
        .collect();
    assert_eq!(plan, ["feature", "acme/widget#5"]);
    let feature = tip_of(&w, "feature");
    let stamps = commits(&w);
    assert!(!stamps.is_empty());
    for commit in stamps {
        assert_eq!(commit, feature);
    }
}

#[test]
fn a_rejected_harness_resolution_is_retried_from_that_commit_keeping_gits_choice_of_commits() {
    let mut w = world();
    // The branch: X, A (conflicts later), a merge of upstream's U1, B.
    git(&w, &w.clone, &["checkout", "-q", "-b", "two", "upstream/main"]);
    commit(&w, &w.clone, &[("x.txt", "X\n")], "X");
    commit(&w, &w.clone, &files(&base("A")), "A");
    upstream_moves(&mut w, &[("u1.txt", "u1\n")]);
    git(&w, &w.clone, &["fetch", "-q", "upstream"]);
    git(&w, &w.clone, &["merge", "-q", "--no-ff", "--no-edit", "upstream/main"]);
    commit(&w, &w.clone, &[("b.txt", "B\n")], "B");
    git(&w, &w.clone, &["checkout", "-q", "main"]);
    let upstream_line = conflicting_line("UPSTREAM");
    upstream_moves(&mut w, &[("base.txt", upstream_line.as_str()), ("u1.txt", "u2\n")]);
    // Settings that would change the replay or move the branch early must not apply.
    for (key, value) in [
        ("rebase.autoSquash", "true"),
        ("rebase.abbreviateCommands", "true"),
        ("rebase.missingCommitsCheck", "error"),
        ("rebase.updateRefs", "true"),
    ] {
        git(&w, &w.clone, &["config", key, value]);
    }
    let old = tip(&w, "two");
    let calls = fresh(&w, "calls").join("n");
    // Call 1 (at A) also writes an unrelated file and is rejected; call 2 resolves A.
    let h = stub_harness(
        &w,
        &counting(
            &calls,
            &format!("[ \"$n\" = 1 ] && echo x > extra.txt\n{}", take_theirs()),
        ),
    );
    configure_own(&w, &["two"], with_harness(&h, json!({})));
    let result = run(&mut w, &["rebase"]);
    code(&result, 0);
    assert_eq!(h.calls(), 2);
    matches(&result.out, r"rebased two: [0-9a-f]{7} to [0-9a-f]{7} \(harness\)");
    assert_eq!(backup_of(&w, "two"), old);
    assert_eq!(
        git(&w, &w.clone, &["log", "--format=%s", "upstream/main..two"])
            .split('\n')
            .collect::<Vec<_>>(),
        ["B", "A", "X"]
    );
    lacks(&git(&w, &w.clone, &["ls-tree", "--name-only", "two"]), "extra.txt");
    assert_eq!(
        [
            git(&w, &w.clone, &["show", "two:base.txt"]),
            git(&w, &w.clone, &["show", "two:u1.txt"])
        ],
        ["one\nA\nthree", "u2"]
    );
}

#[test]
fn a_rebase_conflict_resolved_once_replays_through_rerere_the_next_time() {
    let mut w = world();
    let old = base_branch(&mut w, "stale", "STALE");
    upstream_base(&mut w, "UPSTREAM");
    configure_own(&w, &["stale"], Extra::default());
    let stopped = run(&mut w, &["rebase"]);
    let tree = stopped_tree(&stopped.out);
    write(&tree, &files(&base("UPSTREAM STALE")));
    git(&w, &tree, &["add", "base.txt"]);
    code(&run(&mut w, &["continue"]), 0);
    git(&w, &w.clone, &["branch", "-f", "stale", &old]);
    git(&w, &w.clone, &["update-ref", "-d", "refs/debaser/rebase-backup/stale"]);
    let again = run(&mut w, &["rebase"]);
    code(&again, 0);
    has(&again.out, "(rerere)");
    assert_eq!(
        git(&w, &w.clone, &["show", "stale:base.txt"]),
        "one\nUPSTREAM STALE\nthree"
    );
}

#[test]
fn a_branch_moved_or_checked_out_while_it_is_rebased_stays_where_it_is() {
    let mut moved = world();
    branch(&mut moved, "mine", &[("mine.txt", "mine\n")]);
    upstream_moves(&mut moved, &[("up.txt", "up\n")]);
    let elsewhere = git(&moved, &moved.clone, &["rev-parse", "main"]);
    configure_own(
        &moved,
        &["mine"],
        Extra::recipe(test_step(&format!("git update-ref refs/heads/mine {elsewhere}"))),
    );
    let result = run(&mut moved, &["rebase"]);
    has(&result.out, "mine: skipped: the branch moved while it was rebased");
    assert_eq!(tip(&moved, "mine"), Some(elsewhere));
    assert_eq!(backup_of(&moved, "mine"), None);

    let mut busy = world();
    let old = branch(&mut busy, "mine", &[("mine.txt", "mine\n")]);
    upstream_moves(&mut busy, &[("up.txt", "up\n")]);
    let other = text(&fresh(&busy, "busy").join("tree"));
    configure_own(
        &busy,
        &["mine"],
        Extra::recipe(test_step(&format!("git worktree add -q \"{other}\" mine"))),
    );
    let checked = run(&mut busy, &["rebase"]);
    has(&checked.out, "mine: skipped: checked out in ");
    assert_eq!(tip(&busy, "mine"), Some(old));
    assert_eq!(backup_of(&busy, "mine"), None);
}

#[test]
fn a_rebased_branch_not_pushed_yet_is_offered_again_and_keeps_its_backup_until_it_is_rebased_again_from_its_new_tip() {
    let (mut w, old) = pushed_mine();
    let first = run_with(&mut w, With::answers(&["n"]), &["rebase"]);
    code(&first, 0);
    let rebased = tip_of(&w, "mine");
    assert_eq!(backup_of(&w, "mine"), Some(old.clone()));
    // Nothing new upstream: the pending push is offered again, not reported as diverged.
    let second = run_with(&mut w, With::answers(&["n"]), &["rebase"]);
    has(&second.out, "mine: rebased earlier, push pending");
    lacks(&second.out, "diverged");
    has(&second.out, "  push: debaser push mine\n");
    assert_eq!(
        try_git(&w, &w.clone, &["rev-parse", "refs/debaser/rebase-lease/mine"]).as_deref(),
        Some(old.as_str())
    );
    assert_eq!(
        try_git(&w, &w.clone, &["rev-parse", "refs/debaser/rebased/mine"]).as_deref(),
        Some(rebased.as_str())
    );
    // A new commit on the rebased branch, then upstream moves again: rebased from
    // the new tip, which becomes the backup; the commit stays.
    git(&w, &w.clone, &["checkout", "-q", "mine"]);
    let added = commit(&w, &w.clone, &[("more.txt", "more\n")], "more");
    git(&w, &w.clone, &["checkout", "-q", "main"]);
    upstream_moves(&mut w, &[("up2.txt", "up\n")]);
    let third = run_with(&mut w, With::answers(&["n"]), &["rebase"]);
    has(&third.out, "rebased mine:");
    assert_eq!(backup_of(&w, "mine"), Some(added));
    assert_eq!(git(&w, &w.clone, &["show", "mine:more.txt"]), "more");
    let pushed = run(&mut w, &["rebase", "--push"]);
    code(&pushed, 0);
    has(&pushed.out, "pushed mine to origin");
    assert!(!behind_upstream(&w, "mine"));
    assert_eq!(on_fork(&w, "mine"), tip_of(&w, "mine"));
    assert_eq!(backup_of(&w, "mine"), None);
    assert!(try_git(&w, &w.clone, &["merge-base", "--is-ancestor", &rebased, "mine"]).is_none());
}

#[test]
fn a_build_merges_an_own_prs_rebased_head_that_is_not_pushed_yet_not_the_old_pr_head() {
    let mut w = world();
    let old = own_pull_request(&mut w, 5, "feature", &[("feature.txt", "f\n")]);
    stub_gh(&mut w, vec![("acme/widget#5", pr_from("feature", "me/widget:feature"))]);
    upstream_moves(&mut w, &[("up.txt", "up\n")]);
    configure_own(&w, &["#5"], Extra::default());
    code(&run_with(&mut w, With::answers(&["n"]), &["rebase"]), 0);
    let rebased = tip_of(&w, "feature");
    assert_ne!(rebased, old);
    code(&run(&mut w, &["build"]), 0);
    assert_eq!(commits(&w), [rebased]);
}

#[test]
fn a_git_rebase_that_fails_before_stopping_is_reported_as_failed_not_as_rebased() {
    let mut w = world();
    let old = branch(&mut w, "mine", &[("mine.txt", "mine\n")]);
    upstream_moves(&mut w, &[("up.txt", "up\n")]);
    let hooks = w.clone.join(".git/hooks");
    fs::create_dir_all(&hooks).unwrap();
    fs::write(hooks.join("pre-rebase"), "#!/bin/sh\necho refusing >&2\nexit 1\n").unwrap();
    fs::set_permissions(hooks.join("pre-rebase"), fs::Permissions::from_mode(0o755)).unwrap();
    configure_own(&w, &["mine"], Extra::default());
    let result = run(&mut w, &["rebase"]);
    has(&result.out, "mine: not rebased: git rebase failed");
    assert_eq!(tip(&w, "mine"), Some(old));
    assert_eq!(backup_of(&w, "mine"), None);
}

#[test]
fn tips_leases_and_pushes_use_the_url_origin_pushes_to() {
    let mut w = world();
    branch(&mut w, "mine", &[("mine.txt", "mine\n")]);
    git(&w, &w.clone, &["push", "-q", "origin", "mine"]);
    let (upstream, fork) = (text(&w.upstream), text(&fork(&w)));
    git(&w, &w.clone, &["remote", "set-url", "origin", &upstream]);
    git(&w, &w.clone, &["remote", "set-url", "--push", "origin", &fork]);
    upstream_moves(&mut w, &[("up.txt", "up\n")]);
    configure_own(&w, &["mine"], Extra::default());
    let result = run(&mut w, &["rebase", "--push"]);
    code(&result, 0);
    has(&result.out, "pushed mine to origin");
    assert_eq!(on_fork(&w, "mine"), tip_of(&w, "mine"));
}

#[test]
fn without_an_origin_nothing_is_rebased_and_worktrees_an_interrupted_run_left_are_removed() {
    let mut w = world();
    let mine = branch(&mut w, "mine", &[("mine.txt", "mine\n")]);
    upstream_moves(&mut w, &[("up.txt", "up\n")]);
    configure_own(&w, &["mine"], Extra::default());
    git(&w, &w.clone, &["fetch", "-q", "upstream"]);
    let left = dir_of(&w).join("work/rebase-mine");
    fs::create_dir_all(dir_of(&w).join("work")).unwrap();
    git(
        &w,
        &w.clone,
        &["worktree", "add", "-q", "--detach", &text(&left), &mine],
    );
    git(&w, &w.clone, &["remote", "remove", "origin"]);
    let result = run(&mut w, &["rebase"]);
    code(&result, 0);
    has(&result.out, "there is no origin remote to push rebased branches to");
    assert_eq!(tip(&w, "mine"), Some(mine));
    assert!(!left.exists());
    lacks(&git(&w, &w.clone, &["worktree", "list"]), "rebase-mine");
}

/// The TypeScript test read the last live events (`item rebase first failed
/// stopped`, `end ok:false`) off an in-process sink; here the live view's
/// card shows them: the branch marked failed, and the stop's headline.
#[test]
fn continuing_a_rebase_run_with_unmerged_files_ends_its_branch_as_stopped() {
    let mut w = world();
    base_branch(&mut w, "first", "FIRST");
    upstream_base(&mut w, "UPSTREAM");
    configure_own(&w, &["first"], Extra::default());
    code(&run(&mut w, &["rebase"]), 2);
    let again = run(&mut w, &["continue"]);
    code(&again, 2);
    has(&again.out, "debaser stopped: first still has unmerged files\n");
    has(&again.out, "  Conflicts    base.txt\n");
    let live = run_with(&mut w, With::live(), &["continue"]);
    code(&live, 2);
    let shown = unpainted(&live.out);
    // Only a failed item gives these: the card's headline names the stage it
    // stopped at, and the branch's line its stop (a headline-only card reads
    // `✗ first still has …`).
    has(&shown, "at rebase: first still has unmerged files\n");
    has(&shown, "✗ first   stopped: unmerged files: base.txt");
    code(&run(&mut w, &["rollback"]), 0);
}

#[test]
fn a_stopped_rebase_run_whose_worktree_is_gone_can_still_be_skipped_or_rolled_back() {
    let mut w = world();
    let stale = base_branch(&mut w, "stale", "STALE");
    upstream_base(&mut w, "UPSTREAM");
    configure_own(&w, &["stale"], Extra::default());
    let stopped = run(&mut w, &["rebase"]);
    fs::remove_dir_all(stopped_tree(&stopped.out)).unwrap();
    let resumed = run(&mut w, &["continue"]);
    code(&resumed, 2);
    has(&resumed.out, "is gone");
    code(&run(&mut w, &["rebase", "--skip-branch"]), 0);
    assert!(state(&w).is_none());
    assert_eq!(tip(&w, "stale"), Some(stale));

    let again = run(&mut w, &["rebase"]);
    fs::remove_dir_all(stopped_tree(&again.out)).unwrap();
    code(&run(&mut w, &["rollback"]), 0);
    assert!(state(&w).is_none());
}

#[test]
fn remote_urls_compare_by_repository_however_they_are_spelled() {
    use debaser::git::remotes::repository_of;
    let same: BTreeSet<String> = [
        "git@GitHub.com:Org/Corgi.git",
        "https://github.com/org/corgi",
        "git@github.com:/org/corgi",
        "ssh://git@github.com:22/org/corgi.git/",
    ]
    .iter()
    .map(|u| repository_of(u))
    .collect();
    assert_eq!(same, BTreeSet::from(["github.com/org/corgi".to_string()]));
    assert_eq!(repository_of("git@github.com:1234/corgi.git"), "github.com/1234/corgi");
    assert_eq!(repository_of("file:///srv/repo"), repository_of("/srv/repo/"));
}

#[test]
fn a_branch_that_was_ahead_of_its_fork_copy_is_still_recognized_as_pending_after_its_rebase() {
    let mut w = world();
    branch(&mut w, "mine", &[("mine.txt", "mine\n")]);
    git(&w, &w.clone, &["push", "-q", "origin", "mine"]);
    git(&w, &w.clone, &["checkout", "-q", "mine"]);
    commit(&w, &w.clone, &[("ahead.txt", "ahead\n")], "ahead");
    git(&w, &w.clone, &["checkout", "-q", "main"]);
    upstream_moves(&mut w, &[("up.txt", "up\n")]);
    configure_own(&w, &["mine"], Extra::default());
    code(&run_with(&mut w, With::answers(&["n"]), &["rebase"]), 0);
    let again = run_with(&mut w, With::answers(&["n"]), &["rebase"]);
    has(&again.out, "mine: rebased earlier, push pending");
    lacks(&again.out, "diverged");
}

#[test]
fn a_rebase_the_user_aborted_in_the_stopped_worktree_is_reported_as_failed_not_rebased() {
    let mut w = world();
    let old = base_branch(&mut w, "stale", "STALE");
    upstream_base(&mut w, "UPSTREAM");
    configure_own(&w, &["stale"], Extra::default());
    let stopped = run(&mut w, &["rebase"]);
    let tree = stopped_tree(&stopped.out);
    git(&w, &tree, &["rebase", "--abort"]);
    let resumed = run(&mut w, &["continue"]);
    code(&resumed, 0);
    has(&resumed.out, "stale: not rebased: the rebase did not complete");
    assert_eq!(tip(&w, "stale"), Some(old));
}

#[test]
fn a_leftover_directory_that_is_no_worktree_is_removed_without_touching_the_users_own_rebase() {
    use debaser::git::rebase::rebase_in_progress;
    let mut w = world();
    branch(&mut w, "mine", &[("mine.txt", "mine\n")]);
    let upstream_line = conflicting_line("UPSTREAM");
    upstream_moves(&mut w, &[("up.txt", "up\n"), ("base.txt", upstream_line.as_str())]);
    configure_own(&w, &["mine"], Extra::default());
    // The user is in the middle of a rebase of their own in the checkout.
    git(&w, &w.clone, &["checkout", "-q", "-b", "own", "main"]);
    commit(&w, &w.clone, &files(&base("OWN")), "own");
    git(&w, &w.clone, &["fetch", "-q", "upstream"]);
    assert!(try_git(&w, &w.clone, &["rebase", "upstream/main"]).is_none());
    assert!(rebase_in_progress(&w.clone));
    let plain = dir_of(&w).join("work/rebase-plain");
    fs::create_dir_all(&plain).unwrap();
    // A worktree of the user's whose directory is away for now keeps its registration.
    let away_dir = fresh(&w, "away");
    let away = away_dir.join("tree");
    git(
        &w,
        &w.clone,
        &["worktree", "add", "-q", "--detach", &text(&away), "main"],
    );
    let tail = format!("/{}/tree", away_dir.file_name().unwrap().to_string_lossy());
    let registered = w.clone.join(".git/worktrees");
    let name = fs::read_dir(&registered)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .find(|n| read(registered.join(n).join("gitdir")).contains(&tail))
        .expect("the away worktree's registration");
    fs::rename(&away, away_dir.join("tree-moved")).unwrap();
    run(&mut w, &["rebase"]);
    assert!(!plain.exists());
    assert!(rebase_in_progress(&w.clone));
    assert!(registered.join(name).exists());
}

#[test]
fn origin_fetching_upstream_and_pushing_to_the_fork_with_several_push_urls_still_rebases_and_pushes() {
    let mut w = world();
    branch(&mut w, "mine", &[("mine.txt", "mine\n")]);
    git(&w, &w.clone, &["push", "-q", "origin", "mine"]);
    let (upstream, fork) = (text(&w.upstream), text(&fork(&w)));
    git(&w, &w.clone, &["remote", "remove", "upstream"]);
    git(&w, &w.clone, &["remote", "set-url", "origin", &upstream]);
    git(&w, &w.clone, &["remote", "set-url", "--push", "origin", &fork]);
    git(&w, &w.clone, &["remote", "set-url", "--add", "--push", "origin", &fork]);
    upstream_moves(&mut w, &[("up.txt", "up\n")]);
    configure_own(&w, &["mine"], Extra::default());
    let result = run(&mut w, &["rebase", "--push"]);
    code(&result, 0);
    has(&result.out, "pushed mine to origin");
    assert_eq!(on_fork(&w, "mine"), tip_of(&w, "mine"));
}

#[test]
fn a_pending_push_stays_offered_while_its_branch_is_checked_out() {
    let (mut w, _) = pushed_mine();
    code(&run_with(&mut w, With::answers(&["n"]), &["rebase"]), 0);
    checked_out(&w, "mine");
    let again = run_with(&mut w, With::answers(&["n"]), &["rebase"]);
    has(&again.out, "mine: rebased earlier, push pending");
    has(&again.out, "  push: debaser push mine\n");
}

#[test]
fn rebase_conflicts_are_recorded_as_harness_calls_in_build_and_in_the_rebase_command() {
    let rebase_call = "- 1 call, 1 accepted, tokens unknown\n- stale rebase conflict try 1: accepted, tokens unknown\n";
    for command in ["build", "rebase"] {
        let mut w = world();
        base_branch(&mut w, "stale", "STALE");
        upstream_base(&mut w, "UPSTREAM");
        let h = stub_harness(&w, take_theirs());
        configure_own(&w, &["stale"], with_harness(&h, json!({})));
        code(&run(&mut w, &[command]), 0);
        has(
            &read(latest(&w).join("report.md")),
            &format!("## Harness\n\n{rebase_call}"),
        );
    }
}

#[test]
fn a_pinned_own_branch_is_never_rebased() {
    let mut w = world();
    let old = branch(&mut w, "mine", &[("mine.txt", "mine\n")]);
    upstream_moves(&mut w, &[("up.txt", "up\n")]);
    configure_own(&w, &["mine"], Extra::default().patch("mine", json!({ "pin": old })));
    let result = run(&mut w, &["build"]);
    code(&result, 0);
    assert_eq!(tip(&w, "mine"), Some(old.clone()));
    assert_eq!(backup_of(&w, "mine"), None);
    assert_eq!(commits(&w), [old]);
}

#[test]
fn a_pinned_branch_keeps_its_commit_when_another_patch_rebases_the_same_branch() {
    let mut w = world();
    let old = own_pull_request(&mut w, 5, "feature", &[("feature.txt", "f\n")]);
    git(&w, &w.clone, &["fetch", "-q", "origin"]);
    git(&w, &w.clone, &["branch", "-q", "feature", "origin/feature"]);
    stub_gh(&mut w, vec![("acme/widget#5", pr_from("feature", "me/widget:feature"))]);
    upstream_moves(&mut w, &[("up.txt", "up\n")]);
    configure_own(
        &w,
        &["feature", "#5"],
        Extra::default().patch("feature", json!({ "pin": old })),
    );
    let result = run_with(&mut w, With::answers(&["n"]), &["build"]);
    code(&result, 0);
    assert!(!behind_upstream(&w, "feature"));
    assert_eq!(commits(&w), [old, tip_of(&w, "feature")]);
}

#[test]
fn with_origin_fetching_upstream_and_pushing_to_the_fork_build_uses_the_forks_newer_copy_of_an_own_branch() {
    let mut w = world();
    branch(&mut w, "mine", &[("mine.txt", "mine\n")]);
    git(&w, &w.clone, &["checkout", "-q", "mine"]);
    commit(&w, &w.clone, &[("more.txt", "more\n")], "more");
    git(&w, &w.clone, &["push", "-q", "origin", "mine"]);
    let pushed = tip_of(&w, "mine");
    git(&w, &w.clone, &["checkout", "-q", "main"]);
    git(&w, &w.clone, &["branch", "-q", "-f", "mine", "mine~1"]);
    let (upstream, fork) = (text(&w.upstream), text(&fork(&w)));
    git(&w, &w.clone, &["remote", "remove", "upstream"]);
    git(&w, &w.clone, &["remote", "set-url", "origin", &upstream]);
    git(&w, &w.clone, &["remote", "set-url", "--push", "origin", &fork]);
    configure(&w, &["mine"], Extra::default());
    let result = run(&mut w, &["build"]);
    code(&result, 0);
    assert_eq!(commits(&w), [pushed]);
}

/// Spec 013, FR-005a: a `rebase --push` on the live view names a branch it
/// left alone as a `!` item, its worktree hint turned into the command.
#[test]
fn a_live_rebase_names_a_branch_it_left_alone_in_its_short_ending() {
    let mut w = world();
    branch(&mut w, "mine", &[("mine.txt", "mine\n")]);
    branch(&mut w, "busy", &[("busy.txt", "busy\n")]);
    upstream_moves(&mut w, &[("up.txt", "up\n")]);
    let tree = checked_out(&w, "busy");
    configure_own(&w, &["mine", "busy"], Extra::default());
    let result = run_with(&mut w, With::live(), &["rebase", "--push"]);
    code(&result, 0);
    let out = unpainted(&result.out);
    // A branch left alone is a problem of a rebase run: the card's head is `◐`.
    let card = &out[out.rfind("◐ rebased own branches").expect("the card")..];
    has(card, " ! needs you\n");
    // The path may wrap after a slash: compared without the spaces.
    let joined: String = card.split_whitespace().collect();
    has(
        &joined,
        format!("!busywasleftalone:checkedoutin{}\n", text(&tree)).trim_end(),
    );
    has(card, "\n       debaser rebase --in-worktree\n");
    has(card, " ✓ done for you\n   1 branch pushed to origin\n");
    lacks(card, "rebases it there");
}
