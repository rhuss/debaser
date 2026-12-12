//! Taking origin's copy of an own branch whose local copy is older (spec 008).
//!
//! The other machine is the test world's seed clone: it rebases an own branch
//! onto upstream and force-pushes it to the fork (`other_machine_rebases`), or
//! adds a commit of its own (`other_machine_commits`), while the clone keeps
//! its older copy. Each test names what it shows: a build or rebase that takes
//! origin's copy, a checked-out branch that is never moved, the undo, the
//! note for a real divergence, `status`, and rebasing off.

use std::fs;
use std::path::Path;

use regex_lite::Regex;
use serde_json::{Value, json};

use crate::common::*;

fn s7(sha: &str) -> &str {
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

#[track_caller]
fn tip_of(w: &World, rev: &str) -> String {
    tip(w, rev).unwrap_or_else(|| panic!("no {rev}"))
}

/// Own branch `name` with one commit of `<name>.txt`, pushed to the fork; its tip.
fn pushed(w: &mut World, name: &str) -> String {
    let (file, text) = (format!("{name}.txt"), format!("{name}\n"));
    let sha = branch(w, name, &[(file.as_str(), text.as_str())]);
    git(w, &w.clone, &["push", "-q", "origin", name]);
    sha
}

/// Upstream moves on with a file of its own.
fn upstream_on(w: &mut World, file: &str) -> String {
    upstream_moves(w, &[(file, "up\n")])
}

/// The progress line of a move.
fn progress(b: &str, old: &str, new: &str) -> String {
    format!("debaser: taking origin's copy of {b} ({} to {})", s7(old), s7(new))
}

/// The move line of a branch that is not checked out.
fn moved(b: &str, old: &str, new: &str) -> String {
    format!(
        "took origin's copy of {b} ({} to {}); undo: git branch -f {b} {old}",
        s7(old),
        s7(new)
    )
}

/// A worktree's path as git lists it (and debaser prints it).
fn listed_at(w: &World, tree: &Path) -> String {
    let wanted = fs::canonicalize(tree).unwrap();
    git(w, &w.clone, &["worktree", "list", "--porcelain"])
        .lines()
        .filter_map(|l| l.strip_prefix("worktree "))
        .find(|p| fs::canonicalize(p).is_ok_and(|p| p == wanted))
        .unwrap_or_else(|| panic!("{} is no worktree", tree.display()))
        .to_string()
}

/// The result document of the latest report.
fn result_doc(w: &World) -> Value {
    let doc: Value = serde_json::from_str(&read(latest(w).join("result.json"))).unwrap();
    doc["result"].clone()
}

/// The patch entry of `doc` shown as `display`.
fn entry<'a>(doc: &'a Value, display: &str) -> &'a Value {
    doc["patches"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["display"] == display)
        .unwrap_or_else(|| panic!("no patch {display} in {doc:#}"))
}

/// An object's keys, in order.
fn keys(v: &Value) -> Vec<String> {
    v.as_object().unwrap().keys().cloned().collect()
}

/// `replacedLocal` sits right after `after` and right before `merges`.
#[track_caller]
fn placed(e: &Value, after: &str) {
    let k = keys(e);
    let at = k
        .iter()
        .position(|x| x == "replacedLocal")
        .unwrap_or_else(|| panic!("{e:#}"));
    assert_eq!(k[at - 1], after, "{k:?}");
    assert_eq!(k[at + 1], "merges", "{k:?}");
}

/// A section of `report.md`, its heading line to the next heading.
fn section(report: &str, title: &str) -> String {
    let start = report
        .find(&format!("## {title}\n"))
        .unwrap_or_else(|| panic!("no {title} in:\n{report}"));
    let rest = &report[start + 3..];
    rest[..rest.find("\n## ").unwrap_or(rest.len())].to_string()
}

/// The commits the installed build merged.
fn merged(w: &World) -> Vec<String> {
    stamped(w).into_iter().map(|s| s.commit).collect()
}

/// Two older copies: `one` is on upstream's tip once moved, `two` is behind
/// it and gets rebased. `(one, one_new, two, two_new)`.
fn two_older(w: &mut World) -> (String, String, String, String) {
    let one = pushed(w, "one");
    let two = pushed(w, "two");
    upstream_on(w, "up1.txt");
    let two_new = other_machine_rebases(w, "two");
    upstream_on(w, "up2.txt");
    let one_new = other_machine_rebases(w, "one");
    (one, one_new, two, two_new)
}

// --- T011: a build takes origin's copy (US1 AS1, SC-001) -------------------

#[test]
fn a_build_takes_origins_copy_of_older_copies_reports_each_move_and_merges_origins_commits() {
    let mut w = world();
    let (one, one_new, two, two_new) = two_older(&mut w);
    configure_own(&w, &["one", "two"], Extra::default());
    let result = run(&mut w, &["build"]);
    code(&result, 0);
    let two_rebased = tip_of(&w, "two");
    assert_ne!(two_rebased, two_new);
    assert_eq!(backup_of(&w, "two"), Some(two_new.clone()));
    assert_eq!(
        [tip_of(&w, "one"), on_fork(&w, "one")],
        [one_new.clone(), one_new.clone()]
    );
    assert_eq!(on_fork(&w, "two"), two_new);
    // One progress line each, after the fetch lines and before the first rebase.
    let err = &result.err;
    let fetched = err.rfind("debaser: fetching ").unwrap();
    let took_one = err
        .find(&progress("one", &one, &one_new))
        .unwrap_or_else(|| panic!("{err}"));
    let took_two = err
        .find(&progress("two", &two, &two_new))
        .unwrap_or_else(|| panic!("{err}"));
    let rebasing = err.find("debaser: rebasing two onto upstream").unwrap();
    assert!(
        fetched < took_one && took_one < took_two && took_two < rebasing,
        "{err}"
    );
    // The summary: the move line before the branch's own line, also for a current one.
    has(&result.out, &format!("  {}\n", moved("one", &one, &one_new)));
    has(
        &result.out,
        &format!(
            "  {}\n  rebased two: {} to {} (clean); undo: git branch -f two refs/debaser/rebase-backup/two",
            moved("two", &two, &two_new),
            s7(&two_new),
            s7(&two_rebased)
        ),
    );
    lacks(&result.all(), "diverged");
    lacks(&result.all(), "adopt");
    assert_eq!(merged(&w), [one_new.clone(), two_rebased]);
    let report = read(latest(&w).join("report.md"));
    let rebased = section(&report, "Rebased branches");
    has(
        &rebased,
        &format!("- {}\n- one: current\n", moved("one", &one, &one_new)),
    );
    has(
        &rebased,
        &format!("- {}\n- rebased two: ", moved("two", &two, &two_new)),
    );
    let doc = result_doc(&w);
    for (b, old, rebase) in [("one", &one, "current"), ("two", &two, "rebased")] {
        let e = entry(&doc, b);
        assert_eq!(
            (&e["rebase"], &e["replacedLocal"]),
            (&json!(rebase), &json!(old)),
            "{e:#}"
        );
        placed(e, "rebase");
    }
}

#[test]
fn build_json_and_an_own_pr_opened_from_a_moved_branch_carry_replaced_local_too() {
    let mut w = world();
    own_pull_request(&mut w, 5, "feature", &[("feature.txt", "f\n")]);
    git(&w, &w.clone, &["fetch", "-q", "origin"]);
    git(&w, &w.clone, &["branch", "-q", "feature", "origin/feature"]);
    let old = tip_of(&w, "feature");
    stub_gh(&mut w, vec![("acme/widget#5", pr_from("feature", "me/widget:feature"))]);
    upstream_on(&mut w, "up.txt");
    let new = other_machine_rebases(&w, "feature");
    configure_own(&w, &["feature", "#5"], Extra::default());
    let result = run(&mut w, &["build", "--json"]);
    code(&result, 0);
    let parsed: Value = serde_json::from_str(&result.out).unwrap_or_else(|e| panic!("{e}: {}", result.out));
    assert_eq!(parsed, result_doc(&w));
    for display in ["feature", "acme/widget#5"] {
        assert_eq!(entry(&parsed, display)["replacedLocal"], json!(old), "{parsed:#}");
    }
    placed(entry(&parsed, "feature"), "rebase");
    assert_eq!(tip_of(&w, "feature"), new);
    let stamps = merged(&w);
    assert!(!stamps.is_empty());
    for commit in stamps {
        assert_eq!(commit, new);
    }
}

// --- T012: a rebase run takes origin's copy --------------------------------

#[test]
fn a_rebase_run_takes_origins_copy_and_rebases_what_is_behind_upstream() {
    let mut w = world();
    let (one, one_new, two, two_new) = two_older(&mut w);
    configure_own(&w, &["one", "two"], Extra::default());
    let result = run(&mut w, &["rebase"]);
    code(&result, 0);
    let two_rebased = tip_of(&w, "two");
    assert_eq!(tip_of(&w, "one"), one_new);
    has(&result.err, &progress("one", &one, &one_new));
    has(&result.err, &progress("two", &two, &two_new));
    has(&result.out, &format!("  {}\n", moved("one", &one, &one_new)));
    // The rebase's undo goes back to origin's commit, the move's to the old local one.
    has(
        &result.out,
        &format!(
            "  {}\n  rebased two: {} to {} (clean); undo: git branch -f two refs/debaser/rebase-backup/two",
            moved("two", &two, &two_new),
            s7(&two_new),
            s7(&two_rebased)
        ),
    );
    assert_eq!(backup_of(&w, "two"), Some(two_new));
}

/// FR-010: a rebase run's output lists no own patches, so a move adds none.
#[test]
fn rebase_json_stays_as_before_when_branches_are_moved() {
    let mut w = world();
    let (one, one_new, _, _) = two_older(&mut w);
    configure_own(&w, &["one", "two", "gone"], Extra::default());
    code(&run(&mut w, &["remove", "gone", "--reason", "x"]), 0);
    let result = run(&mut w, &["rebase", "--json"]);
    code(&result, 0);
    assert_eq!(tip_of(&w, "one"), one_new);
    let doc: Value = serde_json::from_str(&result.out).unwrap_or_else(|e| panic!("{e}: {}", result.out));
    assert_eq!(doc, result_doc(&w));
    let patches = doc["patches"].as_array().unwrap();
    assert_eq!(patches.len(), 1, "{doc:#}");
    assert_eq!(patches[0]["state"], "retired");
    lacks(&result.out, "replacedLocal");
    lacks(&result.out, &one);
}

// --- T013: checked out in a worktree (US1 AS2, FR-003) ---------------------

/// `one` an older copy whose origin copy is behind upstream again, checked
/// out in a worktree: `(one, new, tree, its listed path)`.
fn older_in_worktree(w: &mut World) -> (String, String, std::path::PathBuf, String) {
    let one = pushed(w, "one");
    upstream_on(w, "up1.txt");
    let new = other_machine_rebases(w, "one");
    upstream_on(w, "up2.txt");
    let tree = checked_out(w, "one");
    let wt = listed_at(w, &tree);
    configure_own(w, &["one"], Extra::default());
    (one, new, tree, wt)
}

/// The rebase phase's line for an older copy a worktree keeps, `why` the
/// worktree's part.
fn held(b: &str, why: &str) -> String {
    format!(
        "  {b}: skipped: the local branch is an older copy of origin/{b}; a build merges origin's copy and leaves the branch and its worktree as they are: {why}\n"
    )
}

/// A worktree's part of [`held`] for a branch checked out there.
fn checked_out_there(wt: &str, new: &str) -> String {
    format!("it is checked out in {wt}; update both with: git -C {wt} reset --keep {new}")
}

#[test]
fn a_checked_out_older_copy_is_never_moved_the_build_merges_origins_commit_and_the_note_gives_the_update() {
    let mut w = world();
    let (one, new, tree, wt) = older_in_worktree(&mut w);
    // Neither a build nor `rebase --in-worktree` moves it or touches the worktree.
    let mut outs = Vec::new();
    for args in [&["build"][..], &["rebase", "--in-worktree"]] {
        let result = run(&mut w, args);
        code(&result, 0);
        has(&result.out, &held("one", &checked_out_there(&wt, &new)));
        lacks(&result.err, "taking origin's copy");
        lacks(&result.out, "took origin's copy");
        assert_eq!(
            [tip_of(&w, "one"), git(&w, &tree, &["rev-parse", "HEAD"])],
            [one.clone(), one.clone()]
        );
        assert_eq!(git(&w, &tree, &["status", "--short"]), "");
        outs.push(result.out);
    }
    assert_eq!(merged(&w), std::slice::from_ref(&new));
    // The printed command updates the branch and the worktree; the next run takes them as they are.
    let line = outs[0]
        .lines()
        .find(|l| l.contains("update both with: "))
        .unwrap_or_else(|| panic!("{}", outs[0]));
    let command = line.split("update both with: ").nth(1).unwrap();
    let words: Vec<&str> = command.split(' ').collect();
    assert_eq!(words[..2], ["git", "-C"], "{command}");
    git(&w, &w.clone, &words[1..]);
    assert_eq!(
        [tip_of(&w, "one"), git(&w, &tree, &["rev-parse", "HEAD"])],
        [new.clone(), new]
    );
    assert_eq!(git(&w, &tree, &["status", "--short"]), "");
    let again = run(&mut w, &["build"]);
    code(&again, 0);
    lacks(&again.all(), "older copy");
}

#[test]
fn the_main_checkout_with_the_branch_checked_out_is_never_moved_either() {
    let mut w = world();
    let one = pushed(&mut w, "one");
    upstream_on(&mut w, "up.txt");
    let new = other_machine_rebases(&w, "one");
    git(&w, &w.clone, &["checkout", "-q", "one"]);
    let wt = listed_at(&w, &w.clone);
    configure_own(&w, &["one"], Extra::default());
    let result = run(&mut w, &["rebase"]);
    code(&result, 0);
    has(&result.out, &held("one", &checked_out_there(&wt, &new)));
    assert_eq!(git(&w, &w.clone, &["rev-parse", "HEAD"]), one);
    assert_eq!(git(&w, &w.clone, &["branch", "--show-current"]), "one");
    assert_eq!(tip_of(&w, "one"), one);
}

/// What a worktree does with an older copy besides having it checked out.
#[derive(Debug, Clone, Copy)]
enum Busy {
    Uncommitted,
    Rebasing,
    Bisecting,
}

#[test]
fn a_worktree_with_changes_or_rebasing_or_bisecting_the_branch_keeps_it_and_the_build_merges_origins_commit() {
    for busy in [Busy::Uncommitted, Busy::Rebasing, Busy::Bisecting] {
        let mut w = world();
        // Two commits of its own, so a bisect has one to check out.
        branch(&mut w, "one", &[("one.txt", "one\n")]);
        git(&w, &w.clone, &["checkout", "-q", "one"]);
        let one = commit(&w, &w.clone, &[("one2.txt", "two\n")], "one: more");
        git(&w, &w.clone, &["checkout", "-q", "main"]);
        git(&w, &w.clone, &["push", "-q", "origin", "one"]);
        upstream_on(&mut w, "up.txt");
        let new = other_machine_rebases(&w, "one");
        if matches!(busy, Busy::Rebasing) {
            // A commit to rebase onto that clashes with the branch.
            branch(&mut w, "clash", &[("one.txt", "clash\n")]);
        }
        let tree = checked_out(&w, "one");
        let wt = listed_at(&w, &tree);
        let why = match busy {
            Busy::Uncommitted => {
                write(&tree, &[("one.txt", "edited\n")]);
                checked_out_there(&wt, &new)
            }
            Busy::Rebasing => {
                assert!(try_git(&w, &tree, &["rebase", "clash"]).is_none());
                format!("{wt} is rebasing it")
            }
            Busy::Bisecting => {
                git(&w, &tree, &["bisect", "start", "HEAD", "HEAD~2"]);
                assert!(try_git(&w, &tree, &["symbolic-ref", "-q", "HEAD"]).is_none());
                format!("{wt} is bisecting it")
            }
        };
        configure_own(&w, &["one"], Extra::default());
        let result = run(&mut w, &["build"]);
        code(&result, 0);
        has(&result.out, &held("one", &why));
        has(&result.out, &format!("  merged one {} about one", s7(&new)));
        assert_eq!(tip_of(&w, "one"), one, "{busy:?}");
        lacks(&result.err, "taking origin's copy");
    }
}

// --- T014: undo and safety (US1 AS4, SC-004, FR-005, FR-005a) --------------

/// Runs the undo command of `b`'s move line in `out` in the clone.
fn undo(w: &World, out: &str, b: &str) {
    let line = out
        .lines()
        .find(|l| l.contains(&format!("took origin's copy of {b} ")))
        .unwrap_or_else(|| panic!("no move of {b} in:\n{out}"));
    let command = line.split("; undo: ").nth(1).unwrap();
    let words: Vec<&str> = command.split(' ').collect();
    assert_eq!(words[0], "git", "{command}");
    git(w, &w.clone, &words[1..]);
}

/// `one` pushed, upstream moved, the other machine rebased it: `(one, new)`.
fn one_older(w: &mut World) -> (String, String) {
    let one = pushed(w, "one");
    upstream_on(w, "up.txt");
    let new = other_machine_rebases(w, "one");
    (one, new)
}

#[test]
fn each_printed_undo_puts_the_branch_back_and_rollback_leaves_the_move() {
    let mut w = world();
    let one = pushed(&mut w, "one");
    configure_own(&w, &["one"], Extra::default());
    // A build to roll back to.
    code(&run(&mut w, &["build"]), 0);
    upstream_on(&mut w, "up.txt");
    let new = other_machine_rebases(&w, "one");
    let built = run(&mut w, &["build"]);
    code(&built, 0);
    assert_eq!(tip_of(&w, "one"), new);
    code(&run(&mut w, &["rollback"]), 0);
    assert_eq!(tip_of(&w, "one"), new);
    undo(&w, &built.out, "one");
    assert_eq!(tip_of(&w, "one"), one);
}

#[test]
fn a_move_that_fails_leaves_the_branch_and_the_build_merges_origins_commit() {
    let mut w = world();
    let (one, new) = one_older(&mut w);
    configure_own(&w, &["one"], Extra::default());
    let lock = w.clone.join(".git/refs/heads/one.lock");
    fs::write(&lock, "").unwrap();
    let result = run(&mut w, &["build"]);
    fs::remove_file(&lock).unwrap();
    code(&result, 0);
    has(
        &result.out,
        "  one: skipped: the local branch is an older copy of origin/one, but taking origin's copy failed: ",
    );
    matches(&result.out, r"taking origin's copy failed: [^\n]*one\.lock");
    has(&result.out, &format!("  merged one {} about one", s7(&new)));
    assert_eq!(tip_of(&w, "one"), one);
}

/// FR-005a for branches that still need a rebase: each failed move leaves its
/// branch alone and unrebased, the build merges origin's commit for it, and
/// the branch between them is moved and rebased as usual.
#[test]
fn failed_moves_of_branches_behind_upstream_leave_them_unrebased_and_merge_origins_commits() {
    let mut w = world();
    let one = pushed(&mut w, "one");
    let two = pushed(&mut w, "two");
    let three = pushed(&mut w, "three");
    upstream_on(&mut w, "up1.txt");
    let one_new = other_machine_rebases(&w, "one");
    let two_new = other_machine_rebases(&w, "two");
    let three_new = other_machine_rebases(&w, "three");
    upstream_on(&mut w, "up2.txt");
    configure_own(&w, &["one", "two", "three"], Extra::default());
    let locks = ["one", "three"].map(|b| w.clone.join(format!(".git/refs/heads/{b}.lock")));
    for lock in &locks {
        fs::write(lock, "").unwrap();
    }
    let result = run(&mut w, &["build"]);
    for lock in &locks {
        fs::remove_file(lock).unwrap();
    }
    code(&result, 0);
    for (b, old) in [("one", &one), ("three", &three)] {
        has(
            &result.out,
            &format!(
                "  {b}: skipped: the local branch is an older copy of origin/{b}, but taking origin's copy failed: "
            ),
        );
        lacks(&result.err, &format!("debaser: rebasing {b} onto upstream"));
        assert_eq!(&tip_of(&w, b), old);
    }
    has(&result.err, "debaser: rebasing two onto upstream");
    let two_rebased = tip_of(&w, "two");
    assert_ne!(two_rebased, two_new);
    has(&result.out, &moved("two", &two, &two_new));
    assert_eq!(merged(&w), [one_new, two_rebased, three_new]);
}

#[test]
fn a_pinned_older_copy_is_never_moved_and_merges_its_pin() {
    for args in [&["build"][..], &["build", "--rebase", "off"]] {
        let mut w = world();
        let (one, _) = one_older(&mut w);
        configure_own(&w, &["one"], Extra::default().patch("one", json!({ "pin": one })));
        let result = run(&mut w, args);
        code(&result, 0);
        has(&result.out, &format!("  merged one {} about one", s7(&one)));
        assert_eq!(tip_of(&w, "one"), one, "{args:?}");
        lacks(&result.all(), "older copy");
        lacks(&result.all(), "origin's copy");
    }
}

#[test]
fn the_published_own_branch_is_never_moved() {
    for args in [&["build"][..], &["build", "--rebase", "off"]] {
        let mut w = world();
        let (one, new) = one_older(&mut w);
        configure_own(&w, &["one"], Extra::default());
        set_publish(&w, Some("origin"), "one");
        let result = run(&mut w, args);
        code(&result, 0);
        assert_eq!(tip_of(&w, "one"), one, "{args:?}");
        has(
            &result.out,
            "  note: one: local branch is an older copy of origin/one; using origin/one\n",
        );
        has(&result.out, &format!("  merged one {} about one", s7(&new)));
        lacks(&result.all(), "origin's copy");
    }
}

#[test]
fn an_older_copy_the_rebase_phase_does_not_look_at_keeps_origins_commit_with_a_note() {
    let mut w = world();
    let (one, new) = one_older(&mut w);
    // Upstream takes the rebased branch as it is: the patch is contained.
    let fork = text(&fork(&w));
    git(&w, &w.seed, &["fetch", "-q", &fork, "one"]);
    git(&w, &w.seed, &["merge", "-q", "--ff-only", "FETCH_HEAD"]);
    git(&w, &w.seed, &["push", "-q", "origin", "main"]);
    configure_own(&w, &["one"], Extra::default());
    let result = run(&mut w, &["build"]);
    code(&result, 0);
    has(
        &result.out,
        "  note: one: local branch is an older copy of origin/one; using origin/one\n",
    );
    has(&result.out, "  skipped one: already contained");
    assert_eq!(tip_of(&w, "one"), one);
    assert_eq!(on_fork(&w, "one"), new);
}

// --- T015: rebasing off (US1 AS5, FR-001, FR-006) --------------------------

#[test]
fn with_rebasing_off_the_build_takes_origins_copy_after_fetching_and_before_resetting() {
    let mut w = world();
    let (one, new) = one_older(&mut w);
    configure_own(&w, &["one"], Extra::default());
    let result = run(&mut w, &["build", "--rebase", "off"]);
    code(&result, 0);
    let err = &result.err;
    let fetched = err.find("debaser: fetching one").unwrap_or_else(|| panic!("{err}"));
    let took = err
        .find(&progress("one", &one, &new))
        .unwrap_or_else(|| panic!("{err}"));
    let reset = err.find("debaser: resetting debaser to upstream/main").unwrap();
    assert!(fetched < took && took < reset, "{err}");
    let lines: Vec<&str> = result.out.lines().collect();
    assert!(lines[0].starts_with("debaser: built "), "{}", result.out);
    assert_eq!(lines[1], format!("  {}", moved("one", &one, &new)));
    assert_eq!([tip_of(&w, "one"), merged(&w)[0].clone()], [new.clone(), new.clone()]);
    let report = read(latest(&w).join("report.md"));
    has(
        &section(&report, "Warnings and notes"),
        &format!("- {}\n", moved("one", &one, &new)),
    );
    let doc = result_doc(&w);
    let e = entry(&doc, "one");
    assert_eq!(e["replacedLocal"], json!(one));
    assert!(e.get("rebase").is_none(), "{e:#}");
    placed(e, "state");
}

#[test]
fn with_rebasing_off_a_checked_out_or_failing_move_notes_why_and_merges_origins_commit() {
    let note =
        "  note: one: local branch is an older copy of origin/one; using origin/one without moving the local branch: ";
    // Checked out in a worktree: never moved.
    let mut w = world();
    let (one, new) = one_older(&mut w);
    let tree = checked_out(&w, "one");
    let wt = listed_at(&w, &tree);
    configure_own(&w, &["one"], Extra::default());
    let result = run(&mut w, &["build", "--rebase", "off"]);
    code(&result, 0);
    has(&result.out, &format!("{note}{}\n", checked_out_there(&wt, &new)));
    has(&result.out, &format!("  merged one {} about one", s7(&new)));
    assert_eq!(
        [tip_of(&w, "one"), git(&w, &tree, &["rev-parse", "HEAD"])],
        [one.clone(), one]
    );
    lacks(&result.err, "taking origin's copy");
    // A move git refuses.
    let mut w = world();
    let (one, new) = one_older(&mut w);
    configure_own(&w, &["one"], Extra::default());
    let lock = w.clone.join(".git/refs/heads/one.lock");
    fs::write(&lock, "").unwrap();
    let result = run(&mut w, &["build", "--rebase", "off"]);
    fs::remove_file(&lock).unwrap();
    code(&result, 0);
    has(&result.out, &format!("{note}taking origin's copy failed: "));
    matches(&result.out, r"taking origin's copy failed: [^\n]*one\.lock");
    has(&result.out, &format!("  merged one {} about one", s7(&new)));
    assert_eq!(tip_of(&w, "one"), one);
}

#[test]
fn with_rebasing_off_a_build_whose_fetch_fails_moves_nothing() {
    let mut w = world();
    let (one, _) = one_older(&mut w);
    configure_own(&w, &["one", "no-such-branch"], Extra::default());
    let result = run(&mut w, &["build", "--rebase", "off"]);
    code(&result, 1);
    lacks(&result.err, "resetting");
    lacks(&result.err, "taking origin's copy");
    assert_eq!(tip_of(&w, "one"), one);
}

#[test]
fn with_rebasing_off_and_origin_unreachable_the_local_branch_is_merged_and_nothing_moves() {
    let mut w = world();
    let (one, new) = one_older(&mut w);
    // The clone's record of origin knows the newer copy: only the fetch's failure keeps it out.
    git(&w, &w.clone, &["fetch", "-q", "origin"]);
    assert_eq!(tip_of(&w, "refs/remotes/origin/one"), new);
    let missing = text(&w.root.join("missing.git"));
    git(&w, &w.clone, &["remote", "set-url", "origin", &missing]);
    configure_own(&w, &["one"], Extra::default());
    let result = run(&mut w, &["build", "--rebase", "off"]);
    code(&result, 0);
    has(
        &result.out,
        "  note: one: could not fetch origin/one; using the local branch\n",
    );
    has(&result.out, &format!("  merged one {} about one", s7(&one)));
    assert_eq!(tip_of(&w, "one"), one);
    lacks(&result.all(), "older copy");
}

/// FR-006, whatever the rebase mode: with `conflicting`, an older copy whose
/// origin commit is behind upstream but merges cleanly is moved and merged as
/// it is, and one a worktree has checked out is merged at origin's commit.
#[test]
fn with_the_conflicting_mode_an_older_copy_that_merges_cleanly_is_moved_but_not_rebased() {
    for in_tree in [false, true] {
        let mut w = world();
        let one = pushed(&mut w, "one");
        upstream_on(&mut w, "up1.txt");
        let new = other_machine_rebases(&w, "one");
        // Behind upstream again, and it merges cleanly.
        upstream_on(&mut w, "up2.txt");
        let tree = in_tree.then(|| checked_out(&w, "one"));
        configure_own(&w, &["one"], Extra::default());
        let result = run(&mut w, &["build", "--rebase", "conflicting"]);
        code(&result, 0);
        lacks(&result.all(), "rebased one");
        assert_eq!(merged(&w), std::slice::from_ref(&new));
        let doc = result_doc(&w);
        let e = entry(&doc, "one");
        match tree {
            None => {
                has(&result.out, &format!("  {}\n", moved("one", &one, &new)));
                assert_eq!(tip_of(&w, "one"), new);
                assert_eq!(e["replacedLocal"], json!(one));
            }
            Some(tree) => {
                let wt = listed_at(&w, &tree);
                has(&result.out, &held("one", &checked_out_there(&wt, &new)));
                lacks(&result.all(), "origin's copy of one");
                assert_eq!(
                    [tip_of(&w, "one"), git(&w, &tree, &["rev-parse", "HEAD"])],
                    [one.clone(), one.clone()]
                );
                assert!(e.get("replacedLocal").is_none(), "{e:#}");
            }
        }
    }
}

// --- T016: once per run, and the live view (FR-006, research R7, R14) ------

/// `one` an older copy on upstream's tip once moved; `two` an older copy
/// behind upstream whose rebase conflicts. `(one, one_new, two, two_new)`.
fn moved_then_conflicting(w: &mut World) -> (String, String, String, String) {
    let one = pushed(w, "one");
    let words = conflicting_line("TWO");
    let two = branch(w, "two", &[("base.txt", words.as_str())]);
    git(w, &w.clone, &["push", "-q", "origin", "two"]);
    upstream_on(w, "up1.txt");
    let two_new = other_machine_rebases(w, "two");
    let theirs = conflicting_line("UPSTREAM");
    upstream_moves(w, &[("base.txt", theirs.as_str())]);
    let one_new = other_machine_rebases(w, "one");
    configure_own(w, &["one", "two"], Extra::default());
    (one, one_new, two, two_new)
}

/// The worktree a rebase stop names.
#[track_caller]
fn stopped_tree(out: &str) -> std::path::PathBuf {
    let re = Regex::new(r"(?m)^  Worktree +(\S+)").unwrap();
    let caps = re.captures(out).unwrap_or_else(|| panic!("no worktree in:\n{out}"));
    std::path::PathBuf::from(&caps[1])
}

#[test]
fn a_stopped_rebase_run_moves_once_and_continue_or_rollback_report_each_move_once() {
    let mut w = world();
    let (one, one_new, two, two_new) = moved_then_conflicting(&mut w);
    let stopped = run(&mut w, &["rebase"]);
    code(&stopped, 2);
    has(&stopped.err, &progress("one", &one, &one_new));
    has(&stopped.err, &progress("two", &two, &two_new));
    assert_eq!(
        [tip_of(&w, "one"), tip_of(&w, "two")],
        [one_new.clone(), two_new.clone()]
    );
    let tree = stopped_tree(&stopped.out);
    write(&tree, &[("base.txt", "one\nRESOLVED\nthree\n")]);
    git(&w, &tree, &["add", "base.txt"]);
    let done = run(&mut w, &["continue"]);
    code(&done, 0);
    lacks(&done.err, "taking origin's copy");
    for line in [moved("one", &one, &one_new), moved("two", &two, &two_new)] {
        assert_eq!(done.out.matches(&line).count(), 1, "{line}\n{}", done.out);
    }

    // Ended instead: the branch whose rebase never finished still shows its move.
    let mut w = world();
    let (one, one_new, two, two_new) = moved_then_conflicting(&mut w);
    code(&run(&mut w, &["rebase"]), 2);
    let ended = run(&mut w, &["rollback"]);
    code(&ended, 0);
    for line in [moved("one", &one, &one_new), moved("two", &two, &two_new)] {
        assert_eq!(ended.out.matches(&line).count(), 1, "{line}\n{}", ended.out);
    }
    assert_eq!(tip_of(&w, "two"), two_new);
}

/// `one` an older copy, and the conflicting `left` and `right` (made on the
/// new upstream, so they need no rebase): a build stops at `right`'s merge.
fn moved_then_stopped(w: &mut World) -> (String, String) {
    let (one, new) = one_older(w);
    git(w, &w.clone, &["fetch", "-q", "upstream"]);
    conflicting(w);
    configure_own(w, &["one", "left", "right"], Extra::default());
    (one, new)
}

#[test]
fn a_build_stopped_after_a_move_reports_the_move_once_after_continue() {
    let mut w = world();
    let (one, new) = moved_then_stopped(&mut w);
    let stopped = run(&mut w, &["build"]);
    code(&stopped, 2);
    has(&stopped.err, &progress("one", &one, &new));
    write(&w.clone, &[("base.txt", "one\nRESOLVED\nthree\n")]);
    git(&w, &w.clone, &["add", "base.txt"]);
    let done = run(&mut w, &["continue"]);
    code(&done, 0);
    lacks(&done.err, "taking origin's copy");
    assert_eq!(done.out.matches(&moved("one", &one, &new)).count(), 1, "{}", done.out);
    assert_eq!(tip_of(&w, "one"), new);
}

#[test]
fn the_live_view_shows_each_move_on_its_row_and_continue_replays_it() {
    // Rebasing on: the rebase stage's rows.
    let mut w = world();
    let (one, one_new, two, two_new) = two_older(&mut w);
    configure_own(&w, &["one", "two"], Extra::default());
    // `two` is rebased: the terminal is asked whether to push it.
    let answers = With {
        live: true,
        ..With::answers(&["n"])
    };
    let result = run_with(&mut w, answers, &["build"]);
    code(&result, 0);
    let out = unpainted(&result.out);
    matches(
        &out,
        &format!(r"one +current: took origin's copy \({} to {}\)", s7(&one), s7(&one_new)),
    );
    matches(
        &out,
        &format!(r"two +rebased: took origin's copy \({} to {}\)", s7(&two), s7(&two_new)),
    );
    let card = &out[out.rfind("✓ built").expect("the card")..];
    has(
        card,
        &format!("took origin's copy of one ({} to {})", s7(&one), s7(&one_new)),
    );
    // Rebasing off: the fetch stage's row.
    let mut w = world();
    let (one, new) = one_older(&mut w);
    configure_own(&w, &["one"], Extra::default());
    let result = run_with(&mut w, With::live(), &["build", "--rebase", "off"]);
    code(&result, 0);
    matches(
        &unpainted(&result.out),
        &format!(r"one +fetched: took origin's copy \({} to {}\)", s7(&one), s7(&new)),
    );
    // `continue` replays the rows from the run state (its stages are done by
    // then, so the view shows them folded: the replayed events carry them).
    for off in [false, true] {
        let mut w = world();
        let (one, new) = moved_then_stopped(&mut w);
        let args: &[&str] = if off { &["build", "--rebase", "off"] } else { &["build"] };
        code(&run(&mut w, args), 2);
        write(&w.clone, &[("base.txt", "one\nRESOLVED\nthree\n")]);
        git(&w, &w.clone, &["add", "base.txt"]);
        let events = w.root.join("continue.events");
        let with = With {
            env: vec![("DEBASER_TEST_EVENTS".into(), text(&events))],
            ..Default::default()
        };
        let resumed = run_with(&mut w, with, &["continue"]);
        code(&resumed, 0);
        lacks(&resumed.err, "taking origin's copy");
        lacks(&resumed.out, "origin's copy failed");
        assert_eq!(
            resumed.out.matches(&moved("one", &one, &new)).count(),
            1,
            "{}",
            resumed.out
        );
        assert_eq!(tip_of(&w, "one"), new);
        let (stage, outcome) = if off {
            ("fetch", "fetched")
        } else {
            ("rebase", "current")
        };
        let detail = format!("took origin's copy ({} to {})", s7(&one), s7(&new));
        let replayed = read(&events)
            .lines()
            .map(|l| serde_json::from_str::<Value>(l).unwrap())
            .any(|e| {
                e["t"] == "item"
                    && e["stage"] == stage
                    && e["id"] == "one"
                    && e["outcome"] == outcome
                    && e["detail"] == detail.as_str()
            });
        assert!(replayed, "no {stage} row of one with {detail:?} in:\n{}", read(&events));
    }
}

// --- T035: a real divergence says what to do (US2, FR-007, FR-008) --------

/// The block that follows a divergence's line, as plain output indents it.
fn block(b: &str, origin: &str, local_only: &[String], take: &str) -> String {
    let mut lines: Vec<String> = local_only.iter().map(|c| format!("    local only: {c}")).collect();
    lines.push(format!("    take origin's copy (drops the local-only commits): {take}"));
    lines.push(format!(
        "    keep the local commits (replaces origin's): git push --force-with-lease=refs/heads/{b}:{origin} origin {b}:refs/heads/{b}"
    ));
    lines.join("\n") + "\n"
}

/// `one` pushed, then a commit of its own here and a different one on the
/// other machine: `(local, origin)`.
fn diverged(w: &mut World) -> (String, String) {
    pushed(w, "one");
    git(w, &w.clone, &["checkout", "-q", "one"]);
    let local = commit(w, &w.clone, &[("local.txt", "l\n")], "one: local");
    git(w, &w.clone, &["checkout", "-q", "main"]);
    let origin = other_machine_commits(w, "one", &[("remote.txt", "r\n")], "one: remote");
    (local, origin)
}

#[test]
fn a_real_divergence_is_left_alone_and_names_its_local_only_commits_and_both_ways_out() {
    let mut w = world();
    let (local, origin) = diverged(&mut w);
    configure_own(&w, &["one"], Extra::default());
    let only = [format!("{} one: local", s7(&local))];
    let take = format!("git branch -f one {origin}");
    let rebased = run(&mut w, &["rebase"]);
    code(&rebased, 0);
    has(
        &rebased.out,
        &format!(
            "  one: skipped: the local branch and origin/one have diverged\n{}",
            block("one", &origin, &only, &take)
        ),
    );
    assert_eq!(tip_of(&w, "one"), local);
    // The build says it twice: in the rebase line and in the merge warning.
    let built = run(&mut w, &["build"]);
    code(&built, 0);
    has(
        &built.out,
        &format!(
            "  one: skipped: the local branch and origin/one have diverged\n{}",
            block("one", &origin, &only, &take)
        ),
    );
    has(
        &built.out,
        &format!(
            "  warning: one: local branch and origin/one have diverged; using the local branch\n{}",
            block("one", &origin, &only, &take)
        ),
    );
    assert_eq!(merged(&w), std::slice::from_ref(&local));
    assert_eq!(tip_of(&w, "one"), local);
    let report = read(latest(&w).join("report.md"));
    let indented = |text: &str| text.replace("\n    ", "\n  ");
    has(
        &section(&report, "Rebased branches"),
        &indented(&format!(
            "- one: skipped: the local branch and origin/one have diverged\n{}",
            block("one", &origin, &only, &take)
        )),
    );
    has(
        &section(&report, "Warnings and notes"),
        &indented(&format!(
            "- warning: one: local branch and origin/one have diverged; using the local branch\n{}",
            block("one", &origin, &only, &take)
        )),
    );
    // Checked out in a worktree: the take command resets it there.
    let mut w = world();
    let (local, origin) = diverged(&mut w);
    let tree = checked_out(&w, "one");
    let wt = listed_at(&w, &tree);
    configure_own(&w, &["one"], Extra::default());
    let result = run(&mut w, &["rebase"]);
    code(&result, 0);
    has(
        &result.out,
        &block(
            "one",
            &origin,
            &[format!("{} one: local", s7(&local))],
            &format!("git -C {wt} reset --keep {origin}"),
        ),
    );
}

#[test]
fn more_than_five_local_only_commits_show_five_newest_first_and_count_the_rest() {
    for (n, rest) in [
        (7, "and 2 more local-only commits"),
        (6, "and 1 more local-only commit"),
    ] {
        let mut w = world();
        pushed(&mut w, "one");
        git(&w, &w.clone, &["checkout", "-q", "one"]);
        let made: Vec<String> = (1..=n)
            .map(|i| {
                let file = format!("l{i}.txt");
                commit(&w, &w.clone, &[(file.as_str(), "l\n")], &format!("local {i}"))
            })
            .collect();
        git(&w, &w.clone, &["checkout", "-q", "main"]);
        let origin = other_machine_commits(&w, "one", &[("remote.txt", "r\n")], "one: remote");
        configure_own(&w, &["one"], Extra::default());
        let result = run(&mut w, &["rebase"]);
        code(&result, 0);
        let shown: Vec<String> = (n - 4..=n)
            .rev()
            .map(|i| format!("    local only: {} local {i}", s7(&made[i - 1])))
            .collect();
        has(
            &result.out,
            &format!(
                "diverged\n{}\n    {rest}\n    take origin's copy (drops the local-only commits): git branch -f one {origin}\n",
                shown.join("\n")
            ),
        );
    }
}

#[test]
fn merges_rewordings_and_other_resolutions_on_either_side_leave_the_branch_alone_and_listed() {
    // A local merge commit: never an equivalent.
    let mut w = world();
    let one = pushed(&mut w, "one");
    upstream_on(&mut w, "up.txt");
    other_machine_rebases(&w, "one");
    git(&w, &w.clone, &["checkout", "-q", "-b", "side", "upstream/main"]);
    commit(&w, &w.clone, &[("side.txt", "s\n")], "side work");
    git(&w, &w.clone, &["checkout", "-q", "one"]);
    git(&w, &w.clone, &["merge", "-q", "--no-ff", "-m", "Merge side", "side"]);
    let merge = tip_of(&w, "one");
    git(&w, &w.clone, &["checkout", "-q", "main"]);
    configure_own(&w, &["one"], Extra::default());
    let result = run(&mut w, &["rebase"]);
    code(&result, 0);
    has(
        &result.out,
        "one: skipped: the local branch and origin/one have diverged\n",
    );
    has(&result.out, &format!("    local only: {} Merge side\n", s7(&merge)));
    assert_eq!(tip_of(&w, "one"), merge);
    assert_ne!(one, tip_of(&w, "one"));
    // Reworded, or changed differently, on the other machine.
    for reword in [true, false] {
        let mut w = world();
        let one = pushed(&mut w, "one");
        upstream_on(&mut w, "up.txt");
        let fork = text(&fork(&w));
        git(&w, &w.seed, &["fetch", "-q", &fork, "one"]);
        git(&w, &w.seed, &["checkout", "-q", "--detach", "FETCH_HEAD"]);
        git(&w, &w.seed, &["rebase", "-q", "main"]);
        if reword {
            git(&w, &w.seed, &["commit", "-q", "--amend", "-m", "one: reworded"]);
        } else {
            write(&w.seed, &[("one.txt", "resolved otherwise\n")]);
            git(&w, &w.seed, &["commit", "-q", "-a", "--amend", "--no-edit"]);
        }
        git(&w, &w.seed, &["push", "-q", "-f", &fork, "HEAD:refs/heads/one"]);
        git(&w, &w.seed, &["checkout", "-q", "main"]);
        configure_own(&w, &["one"], Extra::default());
        let result = run(&mut w, &["rebase"]);
        code(&result, 0);
        has(
            &result.out,
            "one: skipped: the local branch and origin/one have diverged\n",
        );
        has(&result.out, &format!("    local only: {} one: change\n", s7(&one)));
        assert_eq!(tip_of(&w, "one"), one);
    }
}

#[test]
fn an_own_pr_opened_from_a_diverged_branch_still_merges_the_prs_head() {
    let mut w = world();
    let head = own_pull_request(&mut w, 5, "feature", &[("feature.txt", "f\n")]);
    git(&w, &w.clone, &["fetch", "-q", "origin"]);
    git(&w, &w.clone, &["branch", "-q", "feature", "origin/feature"]);
    git(&w, &w.clone, &["checkout", "-q", "feature"]);
    let local = commit(&w, &w.clone, &[("local.txt", "l\n")], "feature: local");
    git(&w, &w.clone, &["checkout", "-q", "main"]);
    other_machine_commits(&w, "feature", &[("remote.txt", "r\n")], "feature: remote");
    stub_gh(&mut w, vec![("acme/widget#5", pr_from("feature", "me/widget:feature"))]);
    configure_own(&w, &["#5", "feature"], Extra::default());
    let result = run(&mut w, &["build"]);
    code(&result, 0);
    assert_eq!(merged(&w), [head, local]);
}

// --- T036: each way out works (SC-003), and the card lists the block -------

/// Runs the command that follows `label` in `out`, in the clone.
fn way_out(w: &World, out: &str, label: &str) {
    let line = out
        .lines()
        .find(|l| l.trim_start().starts_with(label))
        .unwrap_or_else(|| panic!("no {label:?} in:\n{out}"));
    let command = line.split_once("): ").unwrap().1;
    let words: Vec<&str> = command.split(' ').collect();
    assert_eq!(words[0], "git", "{command}");
    git(w, &w.clone, &words[1..]);
}

#[test]
fn following_either_printed_command_ends_the_divergence() {
    let mut w = world();
    let (local, _) = diverged(&mut w);
    configure_own(&w, &["one"], Extra::default());
    let first = run(&mut w, &["rebase"]);
    code(&first, 0);
    way_out(&w, &first.out, "keep the local commits");
    assert_eq!(on_fork(&w, "one"), local);
    let built = run(&mut w, &["build"]);
    code(&built, 0);
    lacks(&built.all(), "diverged");
    lacks(&built.all(), "local only:");
    assert_eq!(merged(&w), std::slice::from_ref(&local));
    // Diverge again, then take origin's copy.
    git(&w, &w.clone, &["checkout", "-q", "one"]);
    let again = commit(&w, &w.clone, &[("again.txt", "a\n")], "one: again");
    git(&w, &w.clone, &["checkout", "-q", "main"]);
    let origin = other_machine_commits(&w, "one", &[("remote2.txt", "r\n")], "one: remote again");
    let second = run(&mut w, &["rebase"]);
    code(&second, 0);
    has(&second.out, &format!("    local only: {} one: again\n", s7(&again)));
    way_out(&w, &second.out, "take origin's copy");
    assert_eq!(tip_of(&w, "one"), origin);
    let built = run(&mut w, &["build"]);
    code(&built, 0);
    lacks(&built.all(), "diverged");
    lacks(&built.all(), "local only:");
    let log = git(&w, &w.clone, &["log", "--format=%s", "one"]);
    lacks(&log, "one: again");
    assert_eq!(merged(&w), [origin]);
}

#[test]
fn a_live_rebase_runs_card_lists_the_divergence_block() {
    let mut w = world();
    let (local, origin) = diverged(&mut w);
    configure_own(&w, &["one"], Extra::default());
    let result = run_with(&mut w, With::live(), &["rebase"]);
    code(&result, 0);
    let out = unpainted(&result.out);
    let card = &out[out.rfind("debaser rebase").expect("the view")..];
    has(card, &format!("local only: {} one: local", s7(&local)));
    // The card may wrap the long commands: compare without the spaces.
    let joined: String = card.split_whitespace().collect();
    let want: String = format!(
        "take origin's copy (drops the local-only commits): git branch -f one {origin}keep the local commits (replaces origin's): git push --force-with-lease=refs/heads/one:{origin} origin one:refs/heads/one"
    )
    .split_whitespace()
    .collect();
    has(&joined, &want);
}

// --- T045: status shows an older copy before the run (US3, FR-009) --------

#[test]
fn status_shows_older_copies_and_divergences_and_moves_nothing() {
    let mut w = world();
    let one = pushed(&mut w, "one");
    let two = pushed(&mut w, "two");
    let (three, _) = {
        pushed(&mut w, "three");
        git(&w, &w.clone, &["checkout", "-q", "three"]);
        let local = commit(&w, &w.clone, &[("local.txt", "l\n")], "three: local");
        git(&w, &w.clone, &["checkout", "-q", "main"]);
        let origin = other_machine_commits(&w, "three", &[("remote.txt", "r\n")], "three: remote");
        (local, origin)
    };
    // `four`: origin's copy is behind upstream, so the next run rebases it after the move.
    let four = pushed(&mut w, "four");
    upstream_on(&mut w, "up0.txt");
    other_machine_rebases(&w, "four");
    // `five`: checked out in a clean worktree, never moved either.
    let five = pushed(&mut w, "five");
    upstream_on(&mut w, "up.txt");
    other_machine_rebases(&w, "one");
    let two_new = other_machine_rebases(&w, "two");
    let five_new = other_machine_rebases(&w, "five");
    let tree = checked_out(&w, "two");
    let wt = listed_at(&w, &tree);
    write(&tree, &[("two.txt", "edited\n")]);
    let clean = checked_out(&w, "five");
    let clean_wt = listed_at(&w, &clean);
    // status reads what git records of origin, without fetching.
    git(&w, &w.clone, &["fetch", "-q", "origin"]);
    git(&w, &w.clone, &["fetch", "-q", "upstream"]);
    configure_own(&w, &["one", "two", "three", "four", "five"], Extra::default());
    let result = run(&mut w, &["status"]);
    code(&result, 0);
    let out = &result.out;
    matches(out, r"(?m)^one .*! older copy of origin ");
    matches(out, r"(?m)^two .*! older copy, checked out ");
    matches(out, r"(?m)^three .*! diverged from origin ");
    matches(out, r"(?m)^four .*! older copy of origin ");
    matches(out, r"(?m)^five .*! older copy, checked out ");
    assert_eq!(
        out.matches("Older copies of origin: the next build or rebase takes origin's copy.\n")
            .count(),
        1,
        "{out}"
    );
    // FR-009: the next run merges origin's copy, leaves the branch and the worktree, and the command updates them.
    for (b, at, new) in [("two", &wt, &two_new), ("five", &clean_wt, &five_new)] {
        has(
            out,
            &format!(
                "{b}: the local branch is an older copy of origin/{b}; a build merges origin's copy and leaves the branch and its worktree as they are: {}\n",
                checked_out_there(at, new)
            ),
        );
    }
    let doc: Value = {
        let r = run(&mut w, &["status", "--json"]);
        code(&r, 0);
        serde_json::from_str(&r.out).unwrap_or_else(|e| panic!("{e}: {}", r.out))
    };
    for (name, kind) in [
        ("one", "stale"),
        ("two", "stale"),
        ("three", "diverged"),
        ("four", "stale"),
        ("five", "stale"),
    ] {
        let e = entry(&doc, name);
        assert_eq!(e["rebase"], kind, "{e:#}");
        assert_eq!(e["rebaseDetail"], json!({ "kind": kind }), "{e:#}");
    }
    // Counted for origin's commit, the one the next run merges: on upstream's tip.
    assert_eq!(entry(&doc, "one")["behind"], 0);
    assert_eq!(entry(&doc, "two")["behind"], 0);
    assert_eq!(entry(&doc, "one")["merges"], true);
    // Nothing moved.
    assert_eq!(
        [
            tip_of(&w, "one"),
            tip_of(&w, "two"),
            tip_of(&w, "three"),
            tip_of(&w, "four"),
            tip_of(&w, "five")
        ],
        [one, two, three, four, five.clone()]
    );
    assert_eq!(git(&w, &clean, &["rev-parse", "HEAD"]), five);
}

#[test]
fn with_rebasing_off_status_shows_no_own_branch_state_as_before() {
    let mut w = world();
    one_older(&mut w);
    git(&w, &w.clone, &["fetch", "-q", "origin"]);
    configure_own(&w, &["one"], Extra::list(json!({ "rebase": "off" })));
    let r = run(&mut w, &["status", "--json"]);
    code(&r, 0);
    let doc: Value = serde_json::from_str(&r.out).unwrap();
    assert_eq!(entry(&doc, "one")["rebase"], Value::Null);
    lacks(&run(&mut w, &["status"]).out, "older copy");
}
