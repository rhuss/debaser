//! Taking origin's copy of an own branch whose local copy is older (spec 008).
//!
//! The other machine is the test world's seed clone: it rebases an own branch
//! onto upstream and force-pushes it to the fork (`other_machine_rebases`), or
//! adds a commit of its own (`other_machine_commits`), while the clone keeps
//! its older copy. Each test names what it shows: a build or rebase that takes
//! origin's copy, a checked-out branch that is never moved, the undo, the
//! note for a real divergence, `status`, and rebasing off. Spec 011: what is
//! left to do is in one block at the end, each command on a line of its own.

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

/// The move line of a branch; its undo is in the end block (spec 011).
fn moved(b: &str, old: &str, new: &str) -> String {
    format!("took origin's copy of {b} ({} to {})", s7(old), s7(new))
}

/// Git's unique abbreviation of `sha`, as the end block's commands name it.
fn short(w: &World, sha: &str) -> String {
    git(w, &w.clone, &["rev-parse", "--short", sha])
}

/// One entry of the end block as the terminal shows it: its branch line,
/// then each way out, a label and the command alone on the next line.
fn entry_text(head: &str, ways: &[(&str, String)]) -> String {
    let mut out = format!("    {head}\n");
    for (label, command) in ways {
        out.push_str(&format!("      {label}:\n        {command}\n"));
    }
    out
}

/// The end block's entry of a move of `b`, with its undo.
fn moved_entry(w: &World, b: &str, old: &str, new: &str) -> String {
    entry_text(
        &format!("{b}: took origin's copy ({} to {})", short(w, old), short(w, new)),
        &[("undo", format!("git branch -f {b} {}", short(w, old)))],
    )
}

/// The command under `label` in `b`'s entry of the end block in `out`.
#[track_caller]
fn command_of(out: &str, b: &str, label: &str) -> String {
    let lines: Vec<&str> = out.lines().collect();
    let at = lines
        .iter()
        .position(|l| l.starts_with(&format!("    {b}: ")) || l.starts_with(&format!("    {b} (")))
        .unwrap_or_else(|| panic!("no entry of {b} in:\n{out}"));
    for (i, l) in lines.iter().enumerate().skip(at + 1) {
        if !l.starts_with("      ") {
            break;
        }
        if l.trim_start().starts_with(label) && l.ends_with(':') {
            return lines[i + 1].trim_start().to_string();
        }
    }
    panic!("no {label:?} under {b} in:\n{out}")
}

/// Runs a printed command as pasted in the clone, where debaser ran (SC-003).
#[track_caller]
fn run_printed(w: &World, command: &str) {
    let words: Vec<&str> = command.split(' ').collect();
    assert_eq!(words[0], "git", "{command}");
    git(w, &w.clone, &words[1..]);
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
    // The summary: each move once, in the end block (spec 013, FR-008).
    lacks(&result.out, &moved("one", &one, &one_new));
    lacks(&result.out, &moved("two", &two, &two_new));
    has(
        &result.out,
        &format!(
            "  rebased two: {} to {} (clean); undo: git branch -f two refs/debaser/rebase-backup/two",
            s7(&two_new),
            s7(&two_rebased)
        ),
    );
    lacks(&result.all(), "diverged");
    lacks(&result.all(), "adopt");
    assert_eq!(merged(&w), [one_new.clone(), two_rebased]);
    let report = read(latest(&w).join("report.md"));
    let rebased = section(&report, "Rebased branches");
    has(&rebased, "- one: current\n");
    has(&rebased, "- rebased two: ");
    lacks(&report, "took origin's copy of");
    // The end block: each move once, with its undo, right before the report (FR-013, FR-016).
    has(
        &result.out,
        &format!(
            "  own branches:\n{}{}  report: ",
            moved_entry(&w, "one", &one, &one_new),
            moved_entry(&w, "two", &two, &two_new)
        ),
    );
    has(
        &section(&report, "Own branches"),
        &format!(
            "- one: took origin's copy ({} to {})\n  - undo:\n    ```\n    git branch -f one {}\n    ```\n",
            short(&w, &one),
            short(&w, &one_new),
            short(&w, &one)
        ),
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
    // Each move once, in the end block with its undo (spec 013, FR-008).
    lacks(&result.out, &moved("one", &one, &one_new));
    has(&result.out, &moved_entry(&w, "one", &one, &one_new));
    // The rebase's undo goes back to origin's commit, the move's to the old local one.
    has(
        &result.out,
        &format!(
            "  rebased two: {} to {} (clean); undo: git branch -f two refs/debaser/rebase-backup/two",
            s7(&two_new),
            s7(&two_rebased)
        ),
    );
    has(&result.out, &moved_entry(&w, "two", &two, &two_new));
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

/// The rebase phase's line for an older copy a worktree keeps: no path, no
/// command (spec 011, FR-013a).
fn held(b: &str) -> String {
    format!("  {b}: skipped: the local branch is an older copy of origin/{b}\n")
}

/// The end block's entry of an older copy checked out in `wt`.
fn held_entry(w: &World, b: &str, used: &str, wt: &str, new: &str) -> String {
    entry_text(
        &format!("{b}: older copy, {used} origin's copy"),
        &[(
            "update the worktree",
            format!("git -C {wt} reset --keep {}", short(w, new)),
        )],
    )
}

/// The end block's entry of a move of `b` together with the worktree `wt`.
fn moved_in_worktree_entry(w: &World, b: &str, old: &str, new: &str, wt: &str) -> String {
    entry_text(
        &format!("{b}: took origin's copy ({} to {})", short(w, old), short(w, new)),
        &[("undo", format!("git -C {wt} reset --keep {}", short(w, old)))],
    )
}

#[test]
fn a_checked_out_older_copy_moves_only_with_in_worktree_and_otherwise_the_block_gives_the_update() {
    let mut w = world();
    let (one, new, tree, wt) = older_in_worktree(&mut w);
    // Without `--in-worktree`, neither a build nor a rebase run moves it or touches the worktree (FR-008).
    for (args, used) in [(&["build"][..], "the build used"), (&["rebase"], "a build uses")] {
        let result = run(&mut w, args);
        code(&result, 0);
        has(&result.out, &held("one"));
        has(&result.out, &held_entry(&w, "one", used, &wt, &new));
        lacks(&result.err, "taking origin's copy");
        lacks(&result.out, "took origin's copy");
        assert_eq!(
            [tip_of(&w, "one"), git(&w, &tree, &["rev-parse", "HEAD"])],
            [one.clone(), one.clone()]
        );
        assert_eq!(git(&w, &tree, &["status", "--short"]), "");
    }
    assert_eq!(merged(&w), std::slice::from_ref(&new));
    // With it, the branch and its worktree take origin's copy, then are rebased there (FR-004).
    let result = run(&mut w, &["rebase", "--in-worktree"]);
    code(&result, 0);
    has(
        &result.err,
        &format!(
            "debaser: taking origin's copy of one in {wt} ({} to {})",
            s7(&one),
            s7(&new)
        ),
    );
    let rebased = tip_of(&w, "one");
    assert_ne!(rebased, new);
    assert!(!behind_upstream(&w, "one"));
    assert_eq!(git(&w, &tree, &["rev-parse", "HEAD"]), rebased);
    assert_eq!(git(&w, &tree, &["status", "--short"]), "");
    lacks(&result.out, &moved("one", &one, &new));
    has(&result.out, &moved_in_worktree_entry(&w, "one", &one, &new, &wt));
    lacks(&result.out, &held("one"));
    lacks(&result.out, "update the worktree");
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
    has(&result.out, &held("one"));
    // The main checkout is the directory debaser ran in: `.`.
    assert!(!wt.is_empty());
    has(&result.out, &held_entry(&w, "one", "a build uses", ".", &new));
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
        // Without `--in-worktree`, uncommitted changes are those of any checked-out branch.
        let (why, label) = match busy {
            Busy::Uncommitted => {
                write(&tree, &[("one.txt", "edited\n")]);
                ("", "update the worktree")
            }
            Busy::Rebasing => {
                assert!(try_git(&w, &tree, &["rebase", "clash"]).is_none());
                (
                    "; the worktree is rebasing it",
                    "finish or abort that rebase, then update the worktree",
                )
            }
            Busy::Bisecting => {
                git(&w, &tree, &["bisect", "start", "HEAD", "HEAD~2"]);
                assert!(try_git(&w, &tree, &["symbolic-ref", "-q", "HEAD"]).is_none());
                (
                    "; the worktree is bisecting it",
                    "finish the bisect (git bisect reset), then update the worktree",
                )
            }
        };
        configure_own(&w, &["one"], Extra::default());
        let result = run(&mut w, &["build"]);
        code(&result, 0);
        has(&result.out, &held("one"));
        has(
            &result.out,
            &entry_text(
                &format!("one: older copy, the build used origin's copy{why}"),
                &[(label, format!("git -C {wt} reset --keep {}", short(&w, &new)))],
            ),
        );
        has(&result.out, &format!("  merged one {} about one", s7(&new)));
        assert_eq!(tip_of(&w, "one"), one, "{busy:?}");
        lacks(&result.err, "taking origin's copy");
    }
}

// --- T014: undo and safety (US1 AS4, SC-004, FR-005, FR-005a) --------------

/// Runs the undo command of `b`'s move in the end block of `out`, in the clone.
fn undo(w: &World, out: &str, b: &str) {
    run_printed(w, &command_of(out, b, "undo"));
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
    has(&result.out, &held("one"));
    // git's error goes to the end block, with the command that updates the branch.
    matches(
        &result.out,
        &format!(
            r"(?m)^    one: older copy, the build used origin's copy\n      taking origin's copy failed: [^\n]*one\.lock[^\n]*; then update the branch:\n        git branch -f one {}$",
            short(&w, &new)
        ),
    );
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
        has(&result.out, &held(b));
        matches(
            &result.out,
            &format!(
                r"(?m)^      taking origin's copy failed: [^\n]*{b}\.lock[^\n]*; then update the branch:\n        git branch -f {b} "
            ),
        );
        lacks(&result.err, &format!("debaser: rebasing {b} onto upstream"));
        assert_eq!(&tip_of(&w, b), old);
    }
    has(&result.err, "debaser: rebasing two onto upstream");
    let two_rebased = tip_of(&w, "two");
    assert_ne!(two_rebased, two_new);
    has(&result.out, &moved_entry(&w, "two", &two, &two_new));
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
    // Spec 013, FR-008: the move once, in the end block.
    lacks(&result.out, &moved("one", &one, &new));
    assert_eq!([tip_of(&w, "one"), merged(&w)[0].clone()], [new.clone(), new.clone()]);
    has(&result.out, &moved_entry(&w, "one", &one, &new));
    let report = read(latest(&w).join("report.md"));
    lacks(&report, &moved("one", &one, &new));
    has(
        &section(&report, "Own branches"),
        &format!(
            "- one: took origin's copy ({} to {})\n",
            short(&w, &one),
            short(&w, &new)
        ),
    );
    let doc = result_doc(&w);
    let e = entry(&doc, "one");
    assert_eq!(e["replacedLocal"], json!(one));
    assert!(e.get("rebase").is_none(), "{e:#}");
    placed(e, "state");
}

#[test]
fn with_rebasing_off_a_checked_out_or_failing_move_is_in_the_block_and_merges_origins_commit() {
    // Checked out in a worktree: never moved.
    let mut w = world();
    let (one, new) = one_older(&mut w);
    let tree = checked_out(&w, "one");
    let wt = listed_at(&w, &tree);
    configure_own(&w, &["one"], Extra::default());
    let result = run(&mut w, &["build", "--rebase", "off"]);
    code(&result, 0);
    lacks(&result.out, "note: one");
    has(&result.out, &held_entry(&w, "one", "the build used", &wt, &new));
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
    lacks(&result.out, "note: one");
    matches(
        &result.out,
        &format!(
            r"(?m)^      taking origin's copy failed: [^\n]*one\.lock[^\n]*; then update the branch:\n        git branch -f one {}$",
            short(&w, &new)
        ),
    );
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
                has(&result.out, &moved_entry(&w, "one", &one, &new));
                assert_eq!(tip_of(&w, "one"), new);
                assert_eq!(e["replacedLocal"], json!(one));
            }
            Some(tree) => {
                let wt = listed_at(&w, &tree);
                has(&result.out, &held("one"));
                has(&result.out, &held_entry(&w, "one", "the build used", &wt, &new));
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
    // Each move once, in the end block (spec 013, FR-008).
    for (b, old, new) in [("one", &one, &one_new), ("two", &two, &two_new)] {
        lacks(&done.out, &moved(b, old, new));
        let entry = moved_entry(&w, b, old, new);
        assert_eq!(done.out.matches(&entry).count(), 1, "{entry}\n{}", done.out);
    }

    // Ended instead: the branch whose rebase never finished still shows its move.
    let mut w = world();
    let (one, one_new, two, two_new) = moved_then_conflicting(&mut w);
    code(&run(&mut w, &["rebase"]), 2);
    let ended = run(&mut w, &["rollback"]);
    code(&ended, 0);
    for (b, old, new) in [("one", &one, &one_new), ("two", &two, &two_new)] {
        lacks(&ended.out, &moved(b, old, new));
        let entry = moved_entry(&w, b, old, new);
        assert_eq!(ended.out.matches(&entry).count(), 1, "{entry}\n{}", ended.out);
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
    // Once, in the end block (spec 013, FR-008).
    lacks(&done.out, &moved("one", &one, &new));
    let entry = moved_entry(&w, "one", &one, &new);
    assert_eq!(done.out.matches(&entry).count(), 1, "{}", done.out);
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
    // The card's short ending counts the moves (spec 013, FR-007).
    let card = &out[out.rfind("✓ built").expect("the card")..];
    has(card, " ✓ done for you\n   2 older copies moved to origin's copy\n");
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
        lacks(&resumed.out, &moved("one", &one, &new));
        assert_eq!(
            resumed.out.matches(&moved_entry(&w, "one", &one, &new)).count(),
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

/// A divergence's entry in the end block: its local-only commits, then both
/// ways out; `origin` as the commands name it (short).
fn block(b: &str, used: &str, origin: &str, local_only: &[String], take: &str) -> String {
    let mut out = format!("    {b}: diverged, {used} your local copy\n");
    for c in local_only {
        out.push_str(&format!("      local only: {c}\n"));
    }
    out.push_str(&format!(
        "      take origin's copy (drops the local-only commits):\n        {take}\n"
    ));
    out.push_str(&format!(
        "      keep the local commits (replaces origin's):\n        git push --force-with-lease=refs/heads/{b}:{origin} origin {b}:refs/heads/{b}\n"
    ));
    out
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
    let o = short(&w, &origin);
    let take = format!("git branch -f one {o}");
    let push = "git push --force-with-lease=refs/heads/one:";
    let rebased = run(&mut w, &["rebase"]);
    code(&rebased, 0);
    has(
        &rebased.out,
        "  one: skipped: the local branch and origin/one have diverged\n",
    );
    has(&rebased.out, &block("one", "a build uses", &o, &only, &take));
    assert_eq!(rebased.out.matches(push).count(), 1, "{}", rebased.out);
    assert_eq!(tip_of(&w, "one"), local);
    // The build says it in the rebase line and the merge warning, one line
    // each, and once in the block (FR-013a).
    let built = run(&mut w, &["build"]);
    code(&built, 0);
    has(
        &built.out,
        "  one: skipped: the local branch and origin/one have diverged\n",
    );
    has(
        &built.out,
        "  warning: one: diverged from origin/one; using the local copy (1 local-only commit)\n",
    );
    has(&built.out, &block("one", "the build used", &o, &only, &take));
    assert_eq!(built.out.matches(push).count(), 1, "{}", built.out);
    assert_eq!(built.out.matches("local only:").count(), 1, "{}", built.out);
    assert_eq!(merged(&w), std::slice::from_ref(&local));
    assert_eq!(tip_of(&w, "one"), local);
    let report = read(latest(&w).join("report.md"));
    has(
        &section(&report, "Rebased branches"),
        "- one: skipped: the local branch and origin/one have diverged\n",
    );
    has(
        &section(&report, "Warnings and notes"),
        "- warning: one: diverged from origin/one; using the local copy (1 local-only commit)\n",
    );
    has(
        &section(&report, "Own branches"),
        &format!(
            "- one: diverged, the build used your local copy\n  - local only: {}\n  - take origin's copy (drops the local-only commits):\n    ```\n    {take}\n    ```\n",
            only[0]
        ),
    );
    assert_eq!(report.matches(push).count(), 1, "{report}");
    // Checked out in a worktree: the take command resets it there.
    let mut w = world();
    let (local, origin) = diverged(&mut w);
    let tree = checked_out(&w, "one");
    let wt = listed_at(&w, &tree);
    configure_own(&w, &["one"], Extra::default());
    let result = run(&mut w, &["rebase"]);
    code(&result, 0);
    let o = short(&w, &origin);
    has(
        &result.out,
        &block(
            "one",
            "a build uses",
            &o,
            &[format!("{} one: local", s7(&local))],
            &format!("git -C {wt} reset --keep {o}"),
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
            .map(|i| format!("      local only: {} local {i}", s7(&made[i - 1])))
            .collect();
        has(
            &result.out,
            &format!(
                "    one: diverged, a build uses your local copy\n{}\n      {rest}\n      take origin's copy (drops the local-only commits):\n        git branch -f one {}\n",
                shown.join("\n"),
                short(&w, &origin)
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
    has(&result.out, &format!("      local only: {} Merge side\n", s7(&merge)));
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
        has(&result.out, &format!("      local only: {} one: change\n", s7(&one)));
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

/// Runs the command under `label` in `one`'s entry of the block in `out`, in the clone.
fn way_out(w: &World, out: &str, label: &str) {
    run_printed(w, &command_of(out, "one", label));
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
    has(&second.out, &format!("      local only: {} one: again\n", s7(&again)));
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
    // The short ending names the divergence; the details have the block (spec 013).
    let short_card = run_with(&mut w, With::live(), &["rebase"]);
    code(&short_card, 0);
    let out = unpainted(&short_card.out);
    has(
        &out,
        "   ! 1 branch diverged from origin; builds use your local copy, and the details give the two ways\n",
    );
    lacks(&out, "local only:");
    let result = run_with(&mut w, With::live(), &["rebase", "--verbose"]);
    code(&result, 0);
    let out = unpainted(&result.out);
    let card = &out[out.rfind("debaser rebase").expect("the view")..];
    has(card, &format!("local only: {} one: local", s7(&local)));
    // The card never wraps a command: each is a line of its own, whole (FR-013).
    let o = short(&w, &origin);
    for command in [
        format!("git branch -f one {o}"),
        format!("git push --force-with-lease=refs/heads/one:{o} origin one:refs/heads/one"),
    ] {
        has(card, &format!("\n        {command}\n"));
        assert_eq!(card.matches(command.as_str()).count(), 1, "{card}");
    }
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
    // An older copy is no warning (spec 011, FR-017); a divergence is.
    matches(out, r"(?m)^one .* older copy of origin ");
    matches(out, r"(?m)^two .* older copy, checked out ");
    matches(out, r"(?m)^three .*! diverged from origin ");
    matches(out, r"(?m)^four .* older copy of origin ");
    matches(out, r"(?m)^five .* older copy, checked out ");
    lacks(out, "! older copy");
    assert_eq!(
        out.matches("Older copies of origin: the next build or rebase takes origin's copy.\n")
            .count(),
        1,
        "{out}"
    );
    // FR-009, FR-017: the next run merges origin's copy and leaves the branch
    // and the worktree; the block's command updates them, or `--in-worktree`.
    for (b, at, new) in [("two", &wt, &two_new), ("five", &clean_wt, &five_new)] {
        has(
            out,
            &entry_text(
                &format!("{b}: older copy, the next build uses origin's copy"),
                &[(
                    "update the worktree, or build with --in-worktree once it has no uncommitted changes",
                    format!("git -C {at} reset --keep {}", short(&w, new)),
                )],
            ),
        );
    }
    has(
        out,
        "    three: diverged, the next build uses your local copy\n      local only: ",
    );
    // Free older copies, which the next build moves, have no entry (FR-016).
    lacks(out, "    one: ");
    lacks(out, "    four: ");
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

// --- spec 011, T015: one block at the end, with commands to paste (US1) ----

/// Two older copies held in worktrees, `one` inside the clone (`trees/one`)
/// and `two` outside it, and `three` diverged, with a directory `sub` in the
/// clone to run from.
struct HeldWorld {
    one_tree: std::path::PathBuf,
    one_new: String,
    two_tree: std::path::PathBuf,
    two_new: String,
    three: String,
    three_origin: String,
}

fn held_and_diverged(w: &mut World) -> HeldWorld {
    pushed(w, "one");
    pushed(w, "two");
    pushed(w, "three");
    git(w, &w.clone, &["checkout", "-q", "three"]);
    let three = commit(w, &w.clone, &[("local.txt", "l\n")], "three: local");
    git(w, &w.clone, &["checkout", "-q", "main"]);
    let three_origin = other_machine_commits(w, "three", &[("remote.txt", "r\n")], "three: remote");
    upstream_on(w, "up.txt");
    let one_new = other_machine_rebases(w, "one");
    let two_new = other_machine_rebases(w, "two");
    let exclude = w.clone.join(".git/info/exclude");
    let mut ignored = fs::read_to_string(&exclude).unwrap_or_default();
    ignored.push_str("trees/\nsub/\n");
    fs::write(&exclude, ignored).unwrap();
    let one_tree = w.clone.join("trees/one");
    git(w, &w.clone, &["worktree", "add", "-q", &text(&one_tree), "one"]);
    fs::create_dir_all(w.clone.join("sub")).unwrap();
    let two_tree = checked_out(w, "two");
    configure_own(w, &["one", "two", "three"], Extra::default());
    HeldWorld {
        one_tree,
        one_new,
        two_tree,
        two_new,
        three,
        three_origin,
    }
}

#[test]
fn a_build_ends_with_one_block_whose_commands_run_where_it_ran_and_do_what_they_say() {
    let mut w = world();
    let h = held_and_diverged(&mut w);
    let (one_wt, two_wt) = (listed_at(&w, &h.one_tree), listed_at(&w, &h.two_tree));
    // Run from a subdirectory: a worktree outside it by its absolute path, never `..`.
    let sub = With::cwd(&w, &w.clone.join("sub"));
    let from_sub = run_with(&mut w, sub, &["build"]);
    code(&from_sub, 0);
    has(
        &from_sub.out,
        &held_entry(&w, "one", "the build used", &one_wt, &h.one_new),
    );
    lacks(&from_sub.out, "git -C ..");
    // Run from the clone: inside it relative, outside absolute, right before `report:`.
    let built = run(&mut w, &["build"]);
    code(&built, 0);
    let o = short(&w, &h.three_origin);
    has(
        &built.out,
        &format!(
            "  own branches:\n{}{}{}  report: ",
            held_entry(&w, "one", "the build used", "trees/one", &h.one_new),
            held_entry(&w, "two", "the build used", &two_wt, &h.two_new),
            block(
                "three",
                "the build used",
                &o,
                &[format!("{} three: local", s7(&h.three))],
                &format!("git branch -f three {o}")
            )
        ),
    );
    // Each command once in the run's output (FR-013a).
    let commands = [
        command_of(&built.out, "one", "update the worktree"),
        command_of(&built.out, "two", "update the worktree"),
        command_of(&built.out, "three", "take origin's copy"),
        command_of(&built.out, "three", "keep the local commits"),
    ];
    for c in &commands {
        assert_eq!(built.all().matches(c.as_str()).count(), 1, "{c}\n{}", built.all());
    }
    // report.md names every worktree by its absolute path.
    let report = read(latest(&w).join("report.md"));
    let own = section(&report, "Own branches");
    has(
        &own,
        &format!("    git -C {one_wt} reset --keep {}\n", short(&w, &h.one_new)),
    );
    has(
        &own,
        &format!("    git -C {two_wt} reset --keep {}\n", short(&w, &h.two_new)),
    );
    // status: the same command, and that --in-worktree updates it too (FR-017).
    let status = run(&mut w, &["status"]);
    code(&status, 0);
    has(
        &status.out,
        &entry_text(
            "one: older copy, the next build uses origin's copy",
            &[(
                "update the worktree, or build with --in-worktree once it has no uncommitted changes",
                commands[0].clone(),
            )],
        ),
    );
    // SC-003: pasted where the build ran, each command does what its label says.
    run_printed(&w, &commands[0]);
    run_printed(&w, &commands[1]);
    for (b, tree, new) in [("one", &h.one_tree, &h.one_new), ("two", &h.two_tree, &h.two_new)] {
        assert_eq!(
            [tip_of(&w, b), git(&w, tree, &["rev-parse", "HEAD"])],
            [new.clone(), new.clone()]
        );
        assert_eq!(git(&w, tree, &["status", "--short"]), "");
    }
    run_printed(&w, &commands[3]);
    assert_eq!(on_fork(&w, "three"), h.three);
    run_printed(&w, &commands[2]);
    assert_eq!(tip_of(&w, "three"), h.three_origin);
}

#[test]
fn the_live_view_gives_each_held_or_diverged_branch_one_row_without_a_path_or_command() {
    let mut w = world();
    let h = held_and_diverged(&mut w);
    let result = run_with(&mut w, With::live(), &["build"]);
    code(&result, 0);
    let out = unpainted(&result.out);
    matches(&out, r"↷ one +older copy, building origin's");
    matches(&out, r"↷ two +older copy, building origin's");
    matches(
        &out,
        r"↷ three +diverged, building your local copy \(1 local-only commit\)",
    );
    for line in out
        .lines()
        .filter(|l| l.contains("older copy, building") || l.contains("diverged, building"))
    {
        assert!(!line.contains('/') && !line.contains("git "), "{line}");
    }
    // The card's short ending counts the older copies and names the
    // divergence; the block is in the details (spec 013, FR-007).
    let card = &out[out.rfind("✓ built").expect("the card")..];
    has(
        card,
        "   ! 1 branch diverged from origin; the build used your local copy, and the details give the two\n",
    );
    has(
        card,
        "   2 older copies left in their worktrees; the build used origin's copy\n",
    );
    lacks(
        card,
        &format!("git -C trees/one reset --keep {}", short(&w, &h.one_new)),
    );
}

#[test]
fn a_stopped_build_has_the_block_in_its_report_and_the_stop_keeps_its_layout() {
    let mut w = world();
    let (_, new) = one_older(&mut w);
    git(&w, &w.clone, &["fetch", "-q", "upstream"]);
    conflicting(&mut w);
    let tree = checked_out(&w, "one");
    let wt = listed_at(&w, &tree);
    configure_own(&w, &["one", "left", "right"], Extra::default());
    let stopped = run(&mut w, &["build"]);
    code(&stopped, 2);
    lacks(&stopped.all(), "own branches:");
    let report = read(latest(&w).join("report.md"));
    has(
        &section(&report, "Own branches"),
        &format!(
            "- one: older copy, the build used origin's copy\n  - update the worktree:\n    ```\n    git -C {wt} reset --keep {}\n    ```\n",
            short(&w, &new)
        ),
    );
}

// --- spec 011, T019: a rebase past changed surroundings (US2, FR-001 to FR-003)

/// Own branch `one` changing line 5 of upstream's `ctx.txt`, pushed; then
/// upstream changes line 3 and the other machine rebases `one` past it.
/// `(one, origin's rebased copy)`.
fn rebased_past_changed_context(w: &mut World) -> (String, String) {
    upstream_moves(w, &[("ctx.txt", CONTEXT)]);
    git(w, &w.clone, &["fetch", "-q", "upstream"]);
    let one = branch(w, "one", &[("ctx.txt", "1\n2\n3\n4\nFIVE\n6\n7\n8\n9\n")]);
    git(w, &w.clone, &["push", "-q", "origin", "one"]);
    let new = upstream_changes_next_to(w, "one");
    (one, new)
}

#[test]
fn a_branch_rebased_past_changed_context_lines_is_an_older_copy_for_status_and_the_build() {
    let mut w = world();
    let (one, new) = rebased_past_changed_context(&mut w);
    // The context lines differ, the added and removed lines do not.
    let context = |rev: &str| git(&w, &w.clone, &["show", "--format=", rev]);
    git(&w, &w.clone, &["fetch", "-q", "origin"]);
    assert_ne!(context(&one), context(&new));
    git(&w, &w.clone, &["fetch", "-q", "upstream"]);
    configure_own(&w, &["one"], Extra::default());
    let status = run(&mut w, &["status"]);
    code(&status, 0);
    matches(&status.out, r"(?m)^one .* older copy of origin ");
    let result = run(&mut w, &["build"]);
    code(&result, 0);
    lacks(&result.all(), "diverged");
    has(&result.err, &progress("one", &one, &new));
    has(&result.out, &moved_entry(&w, "one", &one, &new));
    assert_eq!(tip_of(&w, "one"), new);
    assert_eq!(merged(&w), std::slice::from_ref(&new));
    assert_eq!(entry(&result_doc(&w), "one")["replacedLocal"], json!(one));
}

#[test]
fn with_rebasing_off_a_branch_rebased_past_changed_context_lines_is_moved_too() {
    let mut w = world();
    let (one, new) = rebased_past_changed_context(&mut w);
    configure_own(&w, &["one"], Extra::default());
    let result = run(&mut w, &["build", "--rebase", "off"]);
    code(&result, 0);
    lacks(&result.all(), "diverged");
    has(&result.err, &progress("one", &one, &new));
    assert_eq!([tip_of(&w, "one"), merged(&w)[0].clone()], [new.clone(), new]);
    assert_eq!(entry(&result_doc(&w), "one")["replacedLocal"], json!(one));
}

#[test]
fn an_amended_line_keeps_a_branch_rebased_past_changed_context_diverged() {
    let mut w = world();
    let (_, new) = rebased_past_changed_context(&mut w);
    // Here the commit gained a changed line the other machine never saw.
    git(&w, &w.clone, &["checkout", "-q", "one"]);
    write(&w.clone, &[("ctx.txt", "1\n2\n3\n4\nFIVE\n6\n7\nEIGHT\n9\n")]);
    git(&w, &w.clone, &["commit", "-q", "-a", "--amend", "--no-edit"]);
    let amended = tip_of(&w, "one");
    git(&w, &w.clone, &["checkout", "-q", "main"]);
    configure_own(&w, &["one"], Extra::default());
    let result = run(&mut w, &["build"]);
    code(&result, 0);
    has(
        &result.out,
        "  one: skipped: the local branch and origin/one have diverged\n",
    );
    has(
        &result.out,
        &format!(
            "    one: diverged, the build used your local copy\n      local only: {} one: change\n",
            s7(&amended)
        ),
    );
    lacks(&result.err, "taking origin's copy");
    assert_eq!(tip_of(&w, "one"), amended);
    assert_eq!(on_fork(&w, "one"), new);
    assert_eq!(merged(&w), [amended]);
}

// --- spec 011, T023: --in-worktree brings held worktrees up to date (US3) --

/// Runs `debaser <args>` with its live events in a file: the run and the
/// rebase or fetch rows it sent, as `(stage, id, outcome, detail)`.
fn with_rows(w: &mut World, args: &[&str]) -> (Run, Vec<(String, String, String, String)>) {
    let events = fresh(w, "events").join("events");
    let with = With {
        env: vec![("DEBASER_TEST_EVENTS".into(), text(&events))],
        ..Default::default()
    };
    let result = run_with(w, with, args);
    let field = |e: &Value, k: &str| e[k].as_str().unwrap_or_default().to_string();
    let rows = read(&events)
        .lines()
        .map(|l| serde_json::from_str::<Value>(l).unwrap())
        .filter(|e| e["t"] == "item" && e["outcome"].is_string())
        .map(|e| {
            (
                field(&e, "stage"),
                field(&e, "id"),
                field(&e, "outcome"),
                field(&e, "detail"),
            )
        })
        .collect();
    (result, rows)
}

#[test]
fn a_build_with_in_worktree_moves_a_clean_worktree_rebases_it_and_lists_only_the_undo() {
    let mut w = world();
    let (one, new, tree, wt) = older_in_worktree(&mut w);
    let (result, rows) = with_rows(&mut w, &["build", "--in-worktree", "--rebase", "all"]);
    code(&result, 0);
    let rebased = tip_of(&w, "one");
    assert_ne!(rebased, new);
    assert_eq!(git(&w, &tree, &["rev-parse", "HEAD"]), rebased);
    assert!(!behind_upstream(&w, "one"));
    let row = (
        "rebase".to_string(),
        "one".to_string(),
        "rebased".to_string(),
        format!("took origin's copy ({} to {})", s7(&one), s7(&new)),
    );
    assert!(rows.contains(&row), "{rows:?}");
    has(
        &result.out,
        &format!(
            "  own branches:\n{}  report: ",
            moved_in_worktree_entry(&w, "one", &one, &new, &wt)
        ),
    );
    lacks(&result.out, "update the worktree");
    assert_eq!(merged(&w), std::slice::from_ref(&rebased));
    assert_eq!(entry(&result_doc(&w), "one")["replacedLocal"], json!(one));
    // The printed undo puts the branch and its worktree back (FR-007, SC-003).
    undo(&w, &result.out, "one");
    assert_eq!(
        [tip_of(&w, "one"), git(&w, &tree, &["rev-parse", "HEAD"])],
        [one.clone(), one]
    );
    assert_eq!(git(&w, &tree, &["symbolic-ref", "--short", "HEAD"]), "one");
    assert_eq!(git(&w, &tree, &["status", "--short"]), "");
}

#[test]
fn with_in_worktree_a_dirty_or_rebasing_worktree_is_left_as_it_is() {
    for rebasing in [false, true] {
        let mut w = world();
        branch(&mut w, "one", &[("one.txt", "one\n")]);
        git(&w, &w.clone, &["push", "-q", "origin", "one"]);
        upstream_on(&mut w, "up.txt");
        let new = other_machine_rebases(&w, "one");
        let one = tip_of(&w, "one");
        if rebasing {
            branch(&mut w, "clash", &[("one.txt", "clash\n")]);
        }
        let tree = checked_out(&w, "one");
        let wt = listed_at(&w, &tree);
        let (reason, label) = if rebasing {
            assert!(try_git(&w, &tree, &["rebase", "clash"]).is_none());
            (
                ("; the worktree is rebasing it", "worktree is rebasing it"),
                "finish or abort that rebase, then update the worktree",
            )
        } else {
            write(&tree, &[("one.txt", "edited\n")]);
            (
                ("; uncommitted changes in the worktree", "uncommitted changes"),
                "stash the changes, then update the worktree",
            )
        };
        configure_own(&w, &["one"], Extra::default());
        let (result, rows) = with_rows(&mut w, &["build", "--in-worktree"]);
        code(&result, 0);
        lacks(&result.err, "taking origin's copy");
        assert_eq!(tip_of(&w, "one"), one);
        let row = (
            "rebase".to_string(),
            "one".to_string(),
            "older-copy".to_string(),
            reason.1.to_string(),
        );
        assert!(rows.contains(&row), "{rows:?}");
        has(
            &result.out,
            &entry_text(
                &format!("one: older copy, the build used origin's copy{}", reason.0),
                &[(label, format!("git -C {wt} reset --keep {}", short(&w, &new)))],
            ),
        );
        assert_eq!(merged(&w), [new]);
    }
}

#[test]
fn with_in_worktree_and_the_conflicting_mode_an_older_copy_that_merges_cleanly_is_moved_not_rebased() {
    let mut w = world();
    let (one, new, tree, wt) = older_in_worktree(&mut w);
    let result = run(&mut w, &["build", "--in-worktree", "--rebase", "conflicting"]);
    code(&result, 0);
    assert_eq!(
        [tip_of(&w, "one"), git(&w, &tree, &["rev-parse", "HEAD"])],
        [new.clone(), new.clone()]
    );
    lacks(&result.all(), "rebased one");
    has(&result.out, &moved_in_worktree_entry(&w, "one", &one, &new, &wt));
    assert_eq!(merged(&w), [new]);
}

#[test]
fn with_in_worktree_the_main_checkout_with_the_branch_checked_out_moves_too() {
    let mut w = world();
    let (one, new) = one_older(&mut w);
    git(&w, &w.clone, &["checkout", "-q", "one"]);
    configure_own(&w, &["one"], Extra::default());
    let result = run(&mut w, &["rebase", "--in-worktree"]);
    code(&result, 0);
    has(
        &result.err,
        &format!(
            "debaser: taking origin's copy of one in . ({} to {})",
            s7(&one),
            s7(&new)
        ),
    );
    assert_eq!(git(&w, &w.clone, &["branch", "--show-current"]), "one");
    assert_eq!([tip_of(&w, "one"), head(&w)], [new.clone(), new.clone()]);
    has(&result.out, &moved_in_worktree_entry(&w, "one", &one, &new, "."));
    // `git -C . reset --keep <old>`, pasted where debaser ran, puts it back.
    undo(&w, &result.out, "one");
    assert_eq!([tip_of(&w, "one"), head(&w)], [one.clone(), one]);
}

#[test]
fn with_rebasing_off_in_worktree_moves_nothing_and_the_block_gives_the_update() {
    let mut w = world();
    let (one, new, tree, wt) = older_in_worktree(&mut w);
    let result = run(&mut w, &["build", "--rebase", "off", "--in-worktree"]);
    code(&result, 0);
    lacks(&result.err, "taking origin's copy");
    assert_eq!(
        [tip_of(&w, "one"), git(&w, &tree, &["rev-parse", "HEAD"])],
        [one.clone(), one]
    );
    has(&result.out, &held_entry(&w, "one", "the build used", &wt, &new));
    assert_eq!(merged(&w), [new]);
}

/// The rebase after the move conflicts: the run stops in the worktree; ended,
/// the branch and its worktree stay at origin's copy, and the move's undo is
/// in the report and in what ending the run prints.
#[test]
fn a_rebase_that_conflicts_after_an_in_worktree_move_leaves_origins_copy_and_the_undo() {
    let mut w = world();
    let words = conflicting_line("ONE");
    let one = branch(&mut w, "one", &[("base.txt", words.as_str())]);
    git(&w, &w.clone, &["push", "-q", "origin", "one"]);
    upstream_on(&mut w, "up1.txt");
    let new = other_machine_rebases(&w, "one");
    let theirs = conflicting_line("UPSTREAM");
    upstream_moves(&mut w, &[("base.txt", theirs.as_str())]);
    let tree = checked_out(&w, "one");
    let wt = listed_at(&w, &tree);
    configure_own(&w, &["one"], Extra::default());
    let stopped = run(&mut w, &["rebase", "--in-worktree"]);
    code(&stopped, 2);
    has(&stopped.err, &format!("debaser: taking origin's copy of one in {wt} "));
    let report = read(latest(&w).join("report.md"));
    has(
        &section(&report, "Own branches"),
        &format!(
            "- one: took origin's copy ({} to {})\n  - undo:\n    ```\n    git -C {wt} reset --keep {}\n    ```\n",
            short(&w, &one),
            short(&w, &new),
            short(&w, &one)
        ),
    );
    let ended = run(&mut w, &["rollback"]);
    code(&ended, 0);
    assert_eq!(
        [tip_of(&w, "one"), git(&w, &tree, &["rev-parse", "HEAD"])],
        [new.clone(), new.clone()]
    );
    assert_eq!(git(&w, &tree, &["status", "--short"]), "");
    has(&ended.out, &moved_in_worktree_entry(&w, "one", &one, &new, &wt));
    assert_eq!(ended.out.matches("reset --keep").count(), 1, "{}", ended.out);
    // Rollback leaves the move; its printed undo takes it back.
    undo(&w, &ended.out, "one");
    assert_eq!(
        [tip_of(&w, "one"), git(&w, &tree, &["rev-parse", "HEAD"])],
        [one.clone(), one]
    );
    assert_eq!(git(&w, &tree, &["status", "--short"]), "");
}

#[test]
fn a_stopped_rebase_in_worktree_run_moves_once_and_continue_reports_the_move_once() {
    let mut w = world();
    let (one, one_new, _, _) = moved_then_conflicting(&mut w);
    let tree = checked_out(&w, "one");
    let wt = listed_at(&w, &tree);
    let stopped = run(&mut w, &["rebase", "--in-worktree"]);
    code(&stopped, 2);
    has(
        &stopped.err,
        &format!(
            "debaser: taking origin's copy of one in {wt} ({} to {})",
            s7(&one),
            s7(&one_new)
        ),
    );
    assert_eq!(git(&w, &tree, &["rev-parse", "HEAD"]), one_new);
    let at = stopped_tree(&stopped.out);
    write(&at, &[("base.txt", "one\nRESOLVED\nthree\n")]);
    git(&w, &at, &["add", "base.txt"]);
    let done = run(&mut w, &["continue"]);
    code(&done, 0);
    lacks(&done.err, "taking origin's copy");
    let undo = format!("git -C {wt} reset --keep {}", short(&w, &one));
    assert_eq!(done.out.matches(&undo).count(), 1, "{}", done.out);
    assert_eq!(
        [tip_of(&w, "one"), git(&w, &tree, &["rev-parse", "HEAD"])],
        [one_new.clone(), one_new]
    );
}

// --- spec 011, T024: the user's run in small (SC-001) ----------------------

/// Two older copies held in clean worktrees and one branch rebased past
/// changed context lines elsewhere: one `build --rebase all --in-worktree`
/// leaves no older copy and no divergence, and every branch ends at the
/// rebased version of origin's copy.
#[test]
fn one_build_with_in_worktree_brings_every_held_and_rebased_elsewhere_branch_up_to_date() {
    let mut w = world();
    upstream_moves(&mut w, &[("ctx.txt", CONTEXT)]);
    git(&w, &w.clone, &["fetch", "-q", "upstream"]);
    branch(&mut w, "three", &[("ctx.txt", "1\n2\n3\n4\nFIVE\n6\n7\n8\n9\n")]);
    git(&w, &w.clone, &["push", "-q", "origin", "three"]);
    pushed(&mut w, "one");
    pushed(&mut w, "two");
    let three_new = upstream_changes_next_to(&mut w, "three");
    let one_new = other_machine_rebases(&w, "one");
    let two_new = other_machine_rebases(&w, "two");
    upstream_on(&mut w, "up2.txt");
    let trees = [checked_out(&w, "one"), checked_out(&w, "two")];
    configure_own(&w, &["one", "two", "three"], Extra::default());
    let (result, rows) = with_rows(&mut w, &["build", "--rebase", "all", "--in-worktree"]);
    code(&result, 0);
    assert!(
        !rows.iter().any(|(_, _, o, _)| o == "older-copy" || o == "diverged"),
        "{rows:?}"
    );
    for gone in ["older copy", "diverged", "update the worktree"] {
        lacks(&result.out, gone);
    }
    git(&w, &w.clone, &["fetch", "-q", "upstream"]);
    for (b, origin) in [("one", &one_new), ("two", &two_new), ("three", &three_new)] {
        let tip = tip_of(&w, b);
        assert_ne!(&tip, origin, "{b}");
        assert!(!behind_upstream(&w, b), "{b}");
        // origin's copy, rebased: its one commit on top of upstream.
        assert_eq!(
            subjects(&w, &format!("upstream/main..{b}")),
            [format!("{b}: change")],
            "{b}"
        );
        assert_eq!(
            git(&w, &w.clone, &["diff", &format!("{origin}^"), origin, "--stat"]),
            git(&w, &w.clone, &["diff", &format!("{tip}^"), &tip, "--stat"]),
            "{b}"
        );
    }
    for (b, tree) in ["one", "two"].iter().zip(&trees) {
        assert_eq!(git(&w, tree, &["rev-parse", "HEAD"]), tip_of(&w, b));
        assert_eq!(git(&w, tree, &["status", "--short"]), "");
    }
}
