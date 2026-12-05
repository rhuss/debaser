//! Port of `tests/integration/tree.test.ts` (see main.rs): the build
//! directory (spec 002). Builds, stops, continue and rollback work in
//! `../clone-debaser`, never in the checkout debaser was started from.
//!
//! The parity scenarios build in `clone-debaser` too and compare the stop
//! lines and prompts naming it; the tests here check the checkouts, the
//! worktree registrations, the refs and the patch list a run must leave as
//! they were. A run state "from an older debaser" is a v2 run state without
//! `start.tree`, written through `debaser::core::runstate`.

use std::fs;
use std::path::{Path, PathBuf};

use debaser::core::runstate::save_run;
use debaser::git::worktree::{main_worktree, remove_worktree, worktree_at};
use regex_lite::Regex;
use serde_json::{Value, json};

use crate::common::*;

/// The registered worktree at `path` as (branch, locked), if any.
fn registered(w: &World, path: &Path) -> Option<(Option<String>, bool)> {
    worktree_at(&w.clone, path).map(|e| (e.branch, e.locked))
}

/// The patch list as written on disk: its `tree`, if any.
fn listed_tree(w: &World) -> Option<String> {
    list_json(w).get("tree").and_then(Value::as_str).map(str::to_string)
}

/// What a build must leave alone in a checkout: its branch, HEAD, its changes
/// with their contents, and its ignored files (build output, installs).
fn checkout_state(w: &World, cwd: &Path) -> [String; 4] {
    [
        git(w, cwd, &["branch", "--show-current"]),
        git(w, cwd, &["rev-parse", "HEAD"]),
        git(w, cwd, &["status", "--porcelain", "--ignored"]),
        git(w, cwd, &["diff", "HEAD"]),
    ]
}

/// What a refused build must leave alone.
fn untouched(w: &World) -> [String; 2] {
    [
        git(
            w,
            &w.clone,
            &["for-each-ref", "--format=%(refname) %(objectname)", "refs/heads"],
        ),
        read(dir_of(w).join("patches.json")),
    ]
}

/// The patch list as an older debaser wrote it: no build directory recorded.
fn forget_tree(w: &World) {
    edit_list(w, |list| {
        list.remove("tree");
    });
}

/// A run state as an older debaser wrote it: no build directory.
fn forget_run_tree(w: &World) {
    let mut s = state(w).expect("a stopped run");
    s.start.tree = None;
    save_run(&dir_of(w), &s).unwrap();
}

/// Whether the integration branch exists in the clone.
fn has_debaser(w: &World) -> bool {
    tip(w, "refs/heads/debaser").is_some()
}

/// `debaser <args>` started in `cwd`.
fn run_in(w: &mut World, cwd: &Path, args: &[&str]) -> Run {
    let with = With::cwd(w, cwd);
    run_with(w, with, args)
}

fn rm(path: &Path) {
    fs::remove_dir_all(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
}

/// The stub recipe with the install step `run` and the dependencies on
/// `package.json`, with `marker` if any.
fn install_recipe(run: &str, marker: Option<&str>) -> StubRecipe {
    let mut r = with_step("install", &["sh", "-c", run]);
    r.dependencies = Some(DependenciesSpec {
        step: "install".into(),
        when_changed: vec!["package.json".into()],
        marker: marker.map(str::to_string),
    });
    r
}

/// A file under the world root that counts the install step's runs.
fn install_count(w: &World) -> PathBuf {
    let dir = w.root.join("installs");
    fs::create_dir_all(&dir).unwrap();
    dir.join("count")
}

#[test]
fn main_worktree_and_worktree_at_read_gits_worktree_list_from_any_worktree() {
    let w = world();
    let other = w.root.join("other");
    git(
        &w,
        &w.clone,
        &["worktree", "add", "-q", "-b", "side", &other.display().to_string()],
    );
    assert_eq!(main_worktree(&other).unwrap(), w.clone);
    assert_eq!(registered(&w, &other), Some((Some("side".into()), false)));
    assert_eq!(registered(&w, &w.root.join("nowhere")), None);
    git(&w, &other, &["checkout", "-q", "--detach"]);
    assert_eq!(registered(&w, &other), Some((None, false)));
    rm(&other);
    // A deleted worktree stays registered until it is pruned.
    assert_eq!(registered(&w, &other), Some((None, false)));
}

#[test]
fn remove_worktree_never_drops_a_locked_registration_even_when_its_directory_is_away() {
    let w = world();
    let away = w.root.join("away");
    let shown = away.display().to_string();
    git(&w, &w.clone, &["worktree", "add", "-q", "--detach", &shown]);
    git(
        &w,
        &w.clone,
        &["worktree", "lock", "--reason", "on a removable volume", &shown],
    );
    rm(&away);
    assert_eq!(registered(&w, &away), Some((None, true)));
    remove_worktree(&w.clone, &away).unwrap();
    assert_eq!(registered(&w, &away), Some((None, true)));
}

// US1

#[test]
fn a_build_leaves_a_dirty_main_checkout_on_a_feature_branch_exactly_as_it_was() {
    let mut w = world();
    branch(&mut w, "mine", &[("mine.txt", "mine\n")]);
    configure_tree(&w, &["mine"], Extra::default());
    git(&w, &w.clone, &["checkout", "-q", "-b", "feature"]);
    write(&w.clone, &[("base.txt", "my edit\n")]);
    let before = checkout_state(&w, &w.clone);
    let result = run(&mut w, &["build"]);
    assert_eq!(result.code, 0, "{}", result.all());
    assert_eq!(checkout_state(&w, &w.clone), before);
    assert_eq!(git(&w, &tree_of(&w), &["branch", "--show-current"]), "debaser");
}

#[test]
fn the_first_build_creates_the_build_directory_beside_the_main_checkout_and_records_it() {
    let mut w = world();
    branch(&mut w, "mine", &[("mine.txt", "mine\n")]);
    configure_tree(&w, &["mine"], Extra::default());
    assert_eq!(listed_tree(&w), None);
    let result = run(&mut w, &["build"]);
    assert_eq!(result.code, 0, "{}", result.all());
    assert!(
        result.err.contains(&format!(
            "creating the build directory {}/clone-debaser from upstream/main",
            w.root.display()
        )),
        "{}",
        result.err
    );
    assert_eq!(git(&w, &tree_of(&w), &["branch", "--show-current"]), "debaser");
    assert_eq!(listed_tree(&w).as_deref(), Some("../clone-debaser"));
    // The build output, the merged patches and the installed artifact live there, not in the checkout.
    assert_eq!(read(tree_of(&w).join("mine.txt")), "mine\n");
    assert!(tree_of(&w).join("out/build").exists());
    assert!(tree_install_path(&w).exists());
    assert!(!w.clone.join("dist/widget-custom").exists());
    assert!(!w.clone.join("mine.txt").exists());
    // result.json names the build directory (FR-020); this debaser wraps it in the v2 envelope.
    let result: Value = serde_json::from_str(&read(latest(&w).join("result.json"))).unwrap();
    assert_eq!(result["result"]["tree"], tree_of(&w).display().to_string());
}

#[test]
fn builds_started_from_the_build_directory_and_from_a_third_worktree_build_in_the_same_place() {
    let mut w = world();
    let third = w.root.join("third");
    branch(&mut w, "mine", &[("mine.txt", "mine\n")]);
    configure_tree(&w, &["mine"], Extra::default());
    assert_eq!(run(&mut w, &["build"]).code, 0);
    let built = git(&w, &w.clone, &["rev-parse", "debaser^{tree}"]);
    let tree = tree_of(&w);
    let from_tree = run_in(&mut w, &tree, &["build"]);
    assert_eq!(from_tree.code, 0, "{}", from_tree.all());
    assert_eq!(git(&w, &w.clone, &["rev-parse", "debaser^{tree}"]), built);
    git(
        &w,
        &w.clone,
        &[
            "worktree",
            "add",
            "-q",
            "--detach",
            &third.display().to_string(),
            "main",
        ],
    );
    let before = checkout_state(&w, &third);
    let result = run_in(&mut w, &third, &["build"]);
    assert_eq!(result.code, 0, "{}", result.all());
    assert!(
        result
            .err
            .contains(&format!("build directory {}; patch list ", tree_of(&w).display())),
        "{}",
        result.err
    );
    assert_eq!(git(&w, &w.clone, &["rev-parse", "debaser^{tree}"]), built);
    assert_eq!(checkout_state(&w, &third), before);
    assert!(!third.join("mine.txt").exists());
    assert_eq!(
        git(&w, &tree_of(&w), &["rev-parse", "HEAD"]),
        git(&w, &w.clone, &["rev-parse", "debaser"])
    );
}

#[test]
fn a_build_rebasing_own_branches_leaves_an_own_branch_checked_out_in_the_main_checkout_alone() {
    let mut w = world();
    branch(&mut w, "mine", &[("mine.txt", "mine\n")]);
    upstream_moves(&mut w, &[("up.txt", "up\n")]);
    configure_tree(&w, &["mine"], Extra::list(json!({ "rebase": null })));
    git(&w, &w.clone, &["checkout", "-q", "mine"]);
    write(&w.clone, &[("mine.txt", "editing\n")]);
    let before = checkout_state(&w, &w.clone);
    let result = run(&mut w, &["build"]);
    assert_eq!(result.code, 0, "{}", result.all());
    assert_eq!(checkout_state(&w, &w.clone), before);
    assert_eq!(read(tree_of(&w).join("mine.txt")), "mine\n");
}

#[test]
fn a_refusal_before_the_run_leaves_no_build_directory_and_records_nothing() {
    let mut w = world();
    branch(&mut w, "debaser-prev", &[("prev.txt", "prev\n")]);
    configure_tree(&w, &["debaser-prev"], Extra::default());
    let result = run(&mut w, &["build"]);
    assert_eq!(result.code, 1, "{}", result.all());
    assert!(result.err.contains("is a branch debaser resets"), "{}", result.err);
    assert!(!tree_of(&w).exists());
    assert_eq!(listed_tree(&w), None);
}

/// `parity:build-install-triggers` shows the install step's runs in the
/// build directory's output; here the runs are counted and the marker found.
#[test]
fn the_first_build_in_a_new_build_directory_installs_later_builds_install_only_when_a_trigger_changed() {
    let mut w = world();
    branch(&mut w, "mine", &[("mine.txt", "mine\n")]);
    let count = install_count(&w);
    let recipe = install_recipe(
        &format!("touch installed.marker; echo x >> \"{}\"", count.display()),
        Some("installed.marker"),
    );
    configure_tree(&w, &["mine"], Extra::recipe(recipe));
    assert_eq!(run(&mut w, &["build"]).code, 0);
    assert_eq!(read(&count), "x\n");
    assert!(tree_of(&w).join("installed.marker").exists());
    assert!(!w.clone.join("installed.marker").exists());
    assert_eq!(run(&mut w, &["build"]).code, 0);
    assert_eq!(read(&count), "x\n");
    commit(
        &w,
        &w.seed,
        &[("package.json", "{\"name\":\"widget\"}\n")],
        "deps change",
    );
    let upstream = w.upstream.display().to_string();
    git(&w, &w.seed, &["push", "-q", &upstream, "HEAD:main"]);
    assert_eq!(run(&mut w, &["build"]).code, 0);
    assert_eq!(read(&count), "x\nx\n");
}

#[test]
fn a_recipe_with_install_triggers_but_no_marker_still_installs_in_a_new_build_directory_then_only_on_a_trigger_change()
{
    let mut w = world();
    branch(&mut w, "mine", &[("mine.txt", "mine\n")]);
    let count = install_count(&w);
    let recipe = install_recipe(&format!("echo x >> \"{}\"", count.display()), None);
    configure_tree(&w, &["mine"], Extra::recipe(recipe));
    assert_eq!(run(&mut w, &["build"]).code, 0);
    assert_eq!(read(&count), "x\n");
    assert!(state(&w).is_none());
    assert_eq!(run(&mut w, &["build"]).code, 0);
    assert_eq!(read(&count), "x\n");
    // Deleted by hand: the recreated directory has nothing installed either.
    rm(&tree_of(&w));
    assert_eq!(run(&mut w, &["build"]).code, 0);
    assert_eq!(read(&count), "x\nx\n");

    // A first build that fails after creating the directory, before any install
    // (a patch that can't be fetched), leaves nothing installed: the next build installs.
    let mut v = world();
    let vcount = install_count(&v);
    let no_marker = || install_recipe(&format!("echo x >> \"{}\"", vcount.display()), None);
    configure_tree(&v, &["gone"], Extra::recipe(no_marker()));
    assert_ne!(run(&mut v, &["build"]).code, 0);
    assert!(tree_of(&v).exists());
    assert!(!vcount.exists());
    branch(&mut v, "mine", &[("mine.txt", "mine\n")]);
    configure_tree(
        &v,
        &["mine"],
        Extra {
            list: json!({ "tree": "../clone-debaser" }),
            ..Extra::recipe(no_marker())
        },
    );
    assert_eq!(run(&mut v, &["build"]).code, 0);
    assert_eq!(read(&vcount), "x\n");
}

#[test]
fn a_build_directory_that_is_a_locked_absent_worktree_is_refused_and_its_registration_kept() {
    let mut w = world();
    branch(&mut w, "mine", &[("mine.txt", "mine\n")]);
    configure_tree(&w, &["mine"], Extra::default());
    assert_eq!(run(&mut w, &["build"]).code, 0);
    let tree = tree_of(&w);
    git(
        &w,
        &w.clone,
        &[
            "worktree",
            "lock",
            "--reason",
            "on a removable volume",
            &tree.display().to_string(),
        ],
    );
    rm(&tree);
    let before = untouched(&w);
    let refused = run(&mut w, &["build"]);
    assert_eq!(refused.code, 1, "{}", refused.all());
    assert!(
        refused
            .err
            .contains("is a locked worktree that is not there; bring it back, or unlock it: git worktree unlock"),
        "{}",
        refused.err
    );
    assert_eq!(registered(&w, &tree), Some((Some("debaser".into()), true)));
    assert_eq!(untouched(&w), before);
}

#[test]
fn rollback_of_a_stopped_run_whose_build_directory_is_a_locked_absent_worktree_refuses_and_keeps_everything() {
    let mut w = world();
    conflicting(&mut w);
    configure_tree(&w, &["left", "right"], Extra::default());
    assert_eq!(run(&mut w, &["build"]).code, 2);
    let tree = tree_of(&w);
    git(&w, &w.clone, &["worktree", "lock", &tree.display().to_string()]);
    rm(&tree);
    let before = untouched(&w);
    let stopped = state(&w).unwrap();
    let refused = run(&mut w, &["rollback"]);
    assert_eq!(refused.code, 1, "{}", refused.all());
    assert!(
        refused
            .err
            .contains("is a locked worktree that is not there; bring it back, or unlock it: git worktree unlock"),
        "{}",
        refused.err
    );
    assert_eq!(state(&w).unwrap().phase, stopped.phase);
    assert_eq!(registered(&w, &tree).map(|r| r.1), Some(true));
    assert_eq!(untouched(&w), before);
}

#[test]
fn rollback_without_a_run_restores_the_installed_artifacts_backup_in_the_build_directory() {
    let mut w = world();
    branch(&mut w, "one", &[("one.txt", "one\n")]);
    branch(&mut w, "two", &[("two.txt", "two\n")]);
    configure_tree(&w, &["one"], Extra::default());
    assert_eq!(run(&mut w, &["build"]).code, 0);
    let first = read(tree_install_path(&w));
    configure_tree(&w, &["one", "two"], Extra::list(json!({ "tree": "../clone-debaser" })));
    assert_eq!(run(&mut w, &["build"]).code, 0);
    assert_ne!(read(tree_install_path(&w)), first);
    let back = run(&mut w, &["rollback"]);
    assert_eq!(back.code, 0, "{}", back.all());
    assert_eq!(read(tree_install_path(&w)), first);
    assert_eq!(
        git(&w, &tree_of(&w), &["rev-parse", "HEAD"]),
        git(&w, &w.clone, &["rev-parse", "debaser"])
    );
    assert!(!w.clone.join("dist").exists());
}

// US2

/// `parity:stop-conflict-continue` and `parity:stop-step-continue` compare
/// the same stop lines and prompts for stops between patches and at a step.
#[test]
fn stops_name_the_build_directory_the_stop_lines_the_agent_prompts_and_the_handoffs() {
    // A patch that conflicts with upstream stops the merge and gets a handoff.
    let mut w = world();
    branch(&mut w, "stale", &[("base.txt", "one\nSTALE\nthree\n")]);
    upstream_moves(&mut w, &[("base.txt", "one\nUPSTREAM\nthree\n")]);
    configure_tree(&w, &["stale"], Extra::default());
    let stopped = run(&mut w, &["build"]);
    assert_eq!(stopped.code, 2, "{}", stopped.all());
    let tree = tree_of(&w).display().to_string();
    assert!(
        stopped.out.contains(&format!("  build directory: {tree}\n")),
        "{}",
        stopped.out
    );
    assert!(
        stopped.out.contains(&format!("run it: cd {tree} && ")),
        "{}",
        stopped.out
    );
    assert!(
        read(latest(&w).join("fix-conflict.md")).contains(&format!("You are working in the build directory {tree}."))
    );
    assert_eq!(handoffs(&w), ["stale.md"]);
    assert!(read(latest(&w).join("handoffs/stale.md")).contains(&format!("- Build directory: {tree}\n")));

    let mut v = world();
    branch(&mut v, "bad", &[("bad.txt", "BROKEN\n")]);
    configure_tree(&v, &["bad"], Extra::default());
    let failed = run(&mut v, &["build"]);
    assert_eq!(failed.code, 3, "{}", failed.all());
    let vtree = tree_of(&v).display().to_string();
    assert!(
        failed.out.contains(&format!("  build directory: {vtree}\n")),
        "{}",
        failed.out
    );
    assert!(
        failed.out.contains(&format!("run it: cd {vtree} && ")),
        "{}",
        failed.out
    );
    assert!(
        read(latest(&v).join("fix-typecheck.md")).contains(&format!("You are working in the build directory {vtree}."))
    );
}

#[test]
fn a_conflict_resolved_in_the_build_directory_continues_from_the_main_checkout() {
    let mut w = world();
    conflicting(&mut w);
    configure_tree(&w, &["left", "right"], Extra::default());
    git(&w, &w.clone, &["checkout", "-q", "-b", "feature"]);
    let before = checkout_state(&w, &w.clone);
    assert_eq!(run(&mut w, &["build"]).code, 2);
    // Still conflicted: continue refuses and points at the build directory.
    let early = run(&mut w, &["continue"]);
    assert_eq!(early.code, 2, "{}", early.all());
    assert!(
        early
            .out
            .contains(&format!("  build directory: {}", tree_of(&w).display())),
        "{}",
        early.out
    );
    write(&tree_of(&w), &[("base.txt", "one\nLEFT and RIGHT\nthree\n")]);
    git(&w, &tree_of(&w), &["add", "base.txt"]);
    let resumed = run(&mut w, &["continue"]);
    assert_eq!(resumed.code, 0, "{}", resumed.all());
    assert_eq!(read(tree_of(&w).join("base.txt")), "one\nLEFT and RIGHT\nthree\n");
    assert_eq!(checkout_state(&w, &w.clone), before);
}

#[test]
fn rollback_of_a_stopped_run_refuses_a_build_directory_switched_to_another_branch_and_switches_nothing() {
    let mut w = world();
    conflicting(&mut w);
    configure_tree(&w, &["left", "right"], Extra::default());
    assert_eq!(run(&mut w, &["build"]).code, 2);
    let tree = tree_of(&w);
    git(&w, &tree, &["merge", "--abort"]);
    git(&w, &tree, &["switch", "-q", "-c", "other"]);
    let refused = run(&mut w, &["rollback"]);
    assert_eq!(refused.code, 1, "{}", refused.all());
    assert!(
        refused
            .err
            .contains("has other checked out, not debaser; switch it back first"),
        "{}",
        refused.err
    );
    assert_eq!(git(&w, &tree, &["branch", "--show-current"]), "other");
    assert_eq!(state(&w).map(|s| s.phase.name()), Some("merge"));
    git(&w, &tree, &["switch", "-q", "debaser"]);
    assert_eq!(run(&mut w, &["rollback"]).code, 0);
    assert!(state(&w).is_none());
}

#[test]
fn rollback_of_a_stopped_run_resets_the_build_directory_and_leaves_the_main_checkout_alone() {
    let mut w = world();
    conflicting(&mut w);
    configure_tree(&w, &["left"], Extra::default());
    assert_eq!(run(&mut w, &["build"]).code, 0);
    let first = git(&w, &w.clone, &["rev-parse", "debaser"]);
    configure_tree(
        &w,
        &["left", "right"],
        Extra::list(json!({ "tree": "../clone-debaser" })),
    );
    git(&w, &w.clone, &["checkout", "-q", "-b", "feature"]);
    write(&w.clone, &[("base.txt", "my edit\n")]);
    let before = checkout_state(&w, &w.clone);
    assert_eq!(run(&mut w, &["build"]).code, 2);
    let back = run(&mut w, &["rollback"]);
    assert_eq!(back.code, 0, "{}", back.all());
    assert_eq!(git(&w, &w.clone, &["rev-parse", "debaser"]), first);
    assert_eq!(git(&w, &tree_of(&w), &["rev-parse", "HEAD"]), first);
    assert_eq!(git(&w, &tree_of(&w), &["status", "--porcelain"]), "");
    assert_eq!(checkout_state(&w, &w.clone), before);

    // After a first run, rollback deletes the integration branch.
    let mut v = world();
    conflicting(&mut v);
    configure_tree(&v, &["left", "right"], Extra::default());
    assert_eq!(run(&mut v, &["build"]).code, 2);
    assert_eq!(run(&mut v, &["rollback"]).code, 0);
    assert!(!has_debaser(&v));
    assert_eq!(git(&v, &v.clone, &["branch", "--show-current"]), "main");
    // The build directory stays, detached, ready for the next build.
    assert!(tree_of(&v).exists());
    assert_eq!(run(&mut v, &["build"]).code, 2);
}

#[test]
fn a_harness_fix_for_a_failing_step_is_made_and_committed_in_the_build_directory() {
    let mut w = world();
    branch(&mut w, "bad", &[("bad.txt", "BROKEN\n")]);
    let h = stub_harness(&w, &format!("pwd > \"$(dirname \"$0\")/cwd\"\n{}", fix_broken()));
    configure_tree(&w, &["bad"], Extra::list(json!({ "harness": h.config(json!({})) })));
    let result = run(&mut w, &["build"]);
    assert_eq!(result.code, 0, "{}", result.all());
    let cwd = PathBuf::from(read(h.bin.join("cwd")).trim());
    assert_eq!(fs::canonicalize(cwd).unwrap(), tree_of(&w));
    assert_eq!(
        git(&w, &tree_of(&w), &["log", "-1", "--format=%B"]),
        "debaser: fix typecheck (agent)\n\nFixed-By: harness"
    );
    assert_eq!(read(tree_of(&w).join("bad.txt")), "fixed\n");
    assert_eq!(git(&w, &w.clone, &["status", "--porcelain"]), "");
}

#[test]
fn an_acceptance_check_runs_in_the_build_directory_against_its_build_output() {
    let mut w = world();
    branch(&mut w, "feature", &[("feature.txt", "feature\n")]);
    configure_tree(
        &w,
        &["feature"],
        Extra::default().patch(
            "feature",
            json!({ "acceptance": { "run": ["sh", "-c", "pwd > \"$1.cwd\"; test -s \"$DEBASER_ARTIFACT\"", "check", "{output}"] } }),
        ),
    );
    let result = run(&mut w, &["build"]);
    assert_eq!(result.code, 0, "{}", result.all());
    let cwd = PathBuf::from(read(tree_of(&w).join("out/build.cwd")).trim());
    assert_eq!(fs::canonicalize(cwd).unwrap(), tree_of(&w));
}

#[test]
fn with_the_build_directory_deleted_during_a_stop_continue_points_at_rollback_which_undoes_the_run_without_it() {
    let mut w = world();
    conflicting(&mut w);
    configure_tree(&w, &["left"], Extra::default());
    assert_eq!(run(&mut w, &["build"]).code, 0);
    let first = git(&w, &w.clone, &["rev-parse", "debaser"]);
    configure_tree(
        &w,
        &["left", "right"],
        Extra::list(json!({ "tree": "../clone-debaser" })),
    );
    assert_eq!(run(&mut w, &["build"]).code, 2);
    rm(&tree_of(&w));
    let refused = run(&mut w, &["continue"]);
    assert_eq!(refused.code, 1, "{}", refused.all());
    assert!(
        refused.err.contains(&format!(
            "the build directory {}/clone-debaser is gone; undo the run with `debaser rollback`",
            w.root.display()
        )),
        "{}",
        refused.err
    );
    let back = run(&mut w, &["rollback"]);
    assert_eq!(back.code, 0, "{}", back.all());
    assert_eq!(git(&w, &w.clone, &["rev-parse", "debaser"]), first);
    assert!(state(&w).is_none());
    let again = run(&mut w, &["build"]);
    assert!(again.err.contains("creating the build directory"), "{}", again.err);
    assert!(tree_of(&w).exists());

    // After a first run, rollback deletes the branch.
    let mut v = world();
    conflicting(&mut v);
    configure_tree(&v, &["left", "right"], Extra::default());
    assert_eq!(run(&mut v, &["build"]).code, 2);
    rm(&tree_of(&v));
    assert_eq!(run(&mut v, &["rollback"]).code, 0);
    assert!(!has_debaser(&v));
    assert!(state(&v).is_none());
}

// US4

#[test]
fn an_existing_integration_branch_becomes_the_build_directory_without_a_rebuild_and_rollback_still_reaches_prev() {
    let mut w = world();
    branch(&mut w, "mine", &[("mine.txt", "mine\n")]);
    // An older debaser built in place and left the checkout on the integration branch.
    configure_tree(&w, &["mine"], Extra::list(json!({ "tree": "." })));
    assert_eq!(run(&mut w, &["build"]).code, 0);
    let old = git(&w, &w.clone, &["rev-parse", "debaser"]);
    git(&w, &w.clone, &["switch", "-q", "main"]);
    forget_tree(&w);
    let result = run(&mut w, &["build"]);
    assert_eq!(result.code, 0, "{}", result.all());
    assert!(
        result.err.contains(&format!(
            "creating the build directory {}/clone-debaser from debaser",
            w.root.display()
        )),
        "{}",
        result.err
    );
    assert_eq!(listed_tree(&w).as_deref(), Some("../clone-debaser"));
    assert_eq!(git(&w, &w.clone, &["rev-parse", "debaser-prev"]), old);
    assert_eq!(git(&w, &w.clone, &["branch", "--show-current"]), "main");
    let back = run(&mut w, &["rollback"]);
    assert_eq!(back.code, 0, "{}", back.all());
    assert_eq!(git(&w, &w.clone, &["rev-parse", "debaser"]), old);
    assert_eq!(git(&w, &tree_of(&w), &["rev-parse", "HEAD"]), old);
    assert_eq!(git(&w, &w.clone, &["branch", "--show-current"]), "main");
}

#[test]
fn a_build_refuses_while_the_main_checkout_holds_the_integration_branch_and_changes_nothing() {
    let mut w = world();
    branch(&mut w, "mine", &[("mine.txt", "mine\n")]);
    configure_tree(&w, &["mine"], Extra::list(json!({ "tree": "." })));
    assert_eq!(run(&mut w, &["build"]).code, 0);
    forget_tree(&w);
    let before = untouched(&w);
    let refused = run(&mut w, &["build"]);
    assert_eq!(refused.code, 1, "{}", refused.all());
    let main = w.clone.display().to_string();
    assert!(
        refused.err.contains(&format!(
            "the main checkout ({main}) has debaser checked out; switch it away first: git -C {main} switch main"
        )),
        "{}",
        refused.err
    );
    assert_eq!(untouched(&w), before);
    assert!(!tree_of(&w).exists());
}

#[test]
fn a_build_refuses_while_another_worktree_holds_the_integration_branch_naming_it() {
    let mut w = world();
    let agent = w.root.join("agent-session");
    branch(&mut w, "mine", &[("mine.txt", "mine\n")]);
    configure_tree(&w, &["mine"], Extra::default());
    assert_eq!(run(&mut w, &["build"]).code, 0);
    git(&w, &tree_of(&w), &["switch", "-q", "--detach"]);
    git(
        &w,
        &w.clone,
        &["worktree", "add", "-q", &agent.display().to_string(), "debaser"],
    );
    let before = untouched(&w);
    let refused = run(&mut w, &["build"]);
    assert_eq!(refused.code, 1, "{}", refused.all());
    assert!(
        Regex::new(r"debaser is checked out in another worktree \(\S*agent-session\); switch it away first")
            .unwrap()
            .is_match(&refused.err),
        "{}",
        refused.err
    );
    assert_eq!(untouched(&w), before);
}

/// A conflict stop as an older debaser left it: in place, with no build
/// directory in the run state or the patch list.
fn legacy_stop(w: &mut World) {
    conflicting(w);
    configure_tree(w, &["left", "right"], Extra::list(json!({ "tree": "." })));
    assert_eq!(run(w, &["build"]).code, 2);
    forget_run_tree(w);
    forget_tree(w);
    assert_eq!(git(w, &w.clone, &["branch", "--show-current"]), "debaser");
}

#[test]
fn a_run_stopped_before_the_build_directory_continues_where_the_integration_branch_is_checked_out() {
    let mut w = world();
    legacy_stop(&mut w);
    write(&w.clone, &[("base.txt", "one\nLEFT and RIGHT\nthree\n")]);
    git(&w, &w.clone, &["add", "base.txt"]);
    let resumed = run(&mut w, &["continue"]);
    assert_eq!(resumed.code, 0, "{}", resumed.all());
    assert!(state(&w).is_none());
    assert_eq!(read(w.clone.join("base.txt")), "one\nLEFT and RIGHT\nthree\n");
    assert!(!tree_of(&w).exists());
}

#[test]
fn a_run_stopped_before_the_build_directory_rolls_back_where_the_integration_branch_is_checked_out() {
    let mut w = world();
    legacy_stop(&mut w);
    let back = run(&mut w, &["rollback"]);
    assert_eq!(back.code, 0, "{}", back.all());
    assert!(state(&w).is_none());
    assert_eq!(git(&w, &w.clone, &["branch", "--show-current"]), "main");
    assert!(!has_debaser(&w));
}

#[test]
fn a_run_stopped_before_the_build_directory_continues_and_rolls_back_in_the_worktree_holding_the_integration_branch_started_from_another_one()
 {
    let mut w = world();
    let other = w.root.join("other");
    legacy_stop(&mut w);
    git(
        &w,
        &w.clone,
        &["worktree", "add", "-q", "--detach", &other.display().to_string()],
    );
    let elsewhere = checkout_state(&w, &other);
    write(&w.clone, &[("base.txt", "one\nLEFT and RIGHT\nthree\n")]);
    git(&w, &w.clone, &["add", "base.txt"]);
    let resumed = run_in(&mut w, &other, &["continue"]);
    assert_eq!(resumed.code, 0, "{}", resumed.all());
    assert_ne!(
        git(&w, &w.clone, &["log", "-1", "--format=%s", "debaser"]),
        git(&w, &w.clone, &["log", "-1", "--format=%s", "main"])
    );
    assert_eq!(
        git(&w, &w.clone, &["status", "--porcelain", "--untracked-files=no"]),
        ""
    );
    assert_eq!(checkout_state(&w, &other), elsewhere);

    let mut v = world();
    let third = v.root.join("third");
    legacy_stop(&mut v);
    git(
        &v,
        &v.clone,
        &["worktree", "add", "-q", "--detach", &third.display().to_string()],
    );
    let untouched_third = checkout_state(&v, &third);
    let back = run_in(&mut v, &third, &["rollback"]);
    assert_eq!(back.code, 0, "{}", back.all());
    assert_eq!(git(&v, &v.clone, &["branch", "--show-current"]), "main");
    assert!(!has_debaser(&v));
    assert_eq!(checkout_state(&v, &third), untouched_third);
}

#[test]
fn a_run_stopped_before_the_build_directory_with_the_integration_branch_checked_out_nowhere_says_where_to_check_it_out()
{
    let mut w = world();
    legacy_stop(&mut w);
    git(&w, &w.clone, &["merge", "--abort"]);
    git(&w, &w.clone, &["switch", "-q", "main"]);
    let refused = run(&mut w, &["continue"]);
    assert_eq!(refused.code, 1, "{}", refused.all());
    assert!(
        refused
            .err
            .contains("no worktree has debaser checked out; check it out again where the run was started"),
        "{}",
        refused.err
    );
}

// US5

#[test]
fn a_build_directory_recorded_as_the_checkout_itself_builds_in_place_and_only_from_a_clean_checkout() {
    let mut w = world();
    branch(&mut w, "mine", &[("mine.txt", "mine\n")]);
    configure_tree(&w, &["mine"], Extra::list(json!({ "tree": "." })));
    assert_eq!(run(&mut w, &["build"]).code, 0);
    assert_eq!(git(&w, &w.clone, &["branch", "--show-current"]), "debaser");
    assert_eq!(read(w.clone.join("mine.txt")), "mine\n");
    assert!(!tree_of(&w).exists());
    write(&w.clone, &[("base.txt", "dirty\n")]);
    let refused = run(&mut w, &["build"]);
    assert_eq!(refused.code, 1, "{}", refused.all());
    assert!(
        refused.err.contains(&format!(
            "the build directory {} has uncommitted changes in: base.txt; commit, stash or discard them first",
            w.clone.display()
        )),
        "{}",
        refused.err
    );
}

// Edge cases

/// `parity:precondition-modified-tree` compares the refusal of a modified
/// tracked file; the untracked file is checked here.
#[test]
fn modified_tracked_files_in_the_build_directory_refuse_a_build_listing_them_untracked_files_never_do() {
    let mut w = world();
    branch(&mut w, "mine", &[("mine.txt", "mine\n")]);
    configure_tree(&w, &["mine"], Extra::default());
    assert_eq!(run(&mut w, &["build"]).code, 0);
    write(&tree_of(&w), &[("scratch.txt", "untracked\n")]);
    let untracked = run(&mut w, &["build"]);
    assert_eq!(untracked.code, 0, "{}", untracked.all());
    write(&tree_of(&w), &[("mine.txt", "experiment\n")]);
    let refused = run(&mut w, &["build"]);
    assert_eq!(refused.code, 1, "{}", refused.all());
    assert!(
        refused.err.contains(&format!(
            "the build directory {} has uncommitted changes in: mine.txt; commit, stash or discard them first",
            tree_of(&w).display()
        )),
        "{}",
        refused.err
    );
}

#[test]
fn a_build_directory_on_another_branch_or_detached_while_the_integration_branch_exists_is_refused() {
    let mut w = world();
    branch(&mut w, "mine", &[("mine.txt", "mine\n")]);
    configure_tree(&w, &["mine"], Extra::default());
    assert_eq!(run(&mut w, &["build"]).code, 0);
    // A second build, so rollback has a previous build to go back to.
    assert_eq!(run(&mut w, &["build"]).code, 0);
    let patches = dir_of(&w).join("patches.json");
    git(&w, &tree_of(&w), &["switch", "-q", "-c", "other"]);
    let other = run(&mut w, &["build"]);
    assert_eq!(other.code, 1, "{}", other.all());
    assert!(
        other.err.contains(&format!(
            "the build directory {} has other checked out, not debaser; switch it back first, or set another path as \"tree\" in {}",
            tree_of(&w).display(),
            patches.display()
        )),
        "{}",
        other.err
    );
    // rollback without a run refuses the same way (FR-007).
    let rollback = run(&mut w, &["rollback"]);
    assert!(
        rollback.err.contains("has other checked out, not debaser"),
        "{}",
        rollback.err
    );
    git(&w, &tree_of(&w), &["switch", "-q", "--detach", "debaser"]);
    let detached = run(&mut w, &["build"]);
    assert_eq!(detached.code, 1, "{}", detached.all());
    assert!(
        detached.err.contains("has a detached HEAD checked out, not debaser"),
        "{}",
        detached.err
    );
}

#[test]
fn a_build_directory_deleted_by_hand_is_recreated_at_its_recorded_path_and_the_build_says_so() {
    let mut w = world();
    branch(&mut w, "mine", &[("mine.txt", "mine\n")]);
    configure_tree(&w, &["mine"], Extra::default());
    assert_eq!(run(&mut w, &["build"]).code, 0);
    rm(&tree_of(&w));
    let again = run(&mut w, &["build"]);
    assert_eq!(again.code, 0, "{}", again.all());
    assert!(
        again.err.contains(&format!(
            "creating the build directory {}/clone-debaser from debaser (it was missing)",
            w.root.display()
        )),
        "{}",
        again.err
    );
    assert_eq!(git(&w, &tree_of(&w), &["branch", "--show-current"]), "debaser");
}

#[test]
fn a_directory_that_is_not_a_worktree_of_this_repository_is_never_used() {
    let mut w = world();
    branch(&mut w, "mine", &[("mine.txt", "mine\n")]);
    // A plain directory at the default path, before anything is recorded.
    fs::create_dir(tree_of(&w)).unwrap();
    configure_tree(&w, &["mine"], Extra::default());
    let refused = run(&mut w, &["build"]);
    assert_eq!(refused.code, 1, "{}", refused.all());
    assert!(
        refused.err.contains(&format!(
            "{}/clone-debaser is not a worktree of this repository; set another path as \"tree\" in {}",
            w.root.display(),
            dir_of(&w).join("patches.json").display()
        )),
        "{}",
        refused.err
    );
    assert_eq!(listed_tree(&w), None);
    // A recorded path that is another repository.
    let elsewhere = w.root.join("elsewhere");
    fs::create_dir(&elsewhere).unwrap();
    git(&w, &elsewhere, &["init", "-q"]);
    configure_tree(&w, &["mine"], Extra::list(json!({ "tree": "../elsewhere" })));
    let foreign = run(&mut w, &["build"]);
    assert_eq!(foreign.code, 1, "{}", foreign.all());
    assert!(
        foreign.err.contains("elsewhere is not a worktree of this repository"),
        "{}",
        foreign.err
    );
}

#[test]
fn a_build_directory_set_by_the_user_is_used_and_kept_as_written() {
    let mut w = world();
    branch(&mut w, "mine", &[("mine.txt", "mine\n")]);
    configure_tree(&w, &["mine"], Extra::list(json!({ "tree": "../elsewhere" })));
    let result = run(&mut w, &["build"]);
    assert_eq!(result.code, 0, "{}", result.all());
    assert_eq!(read(w.root.join("elsewhere/mine.txt")), "mine\n");
    assert_eq!(listed_tree(&w).as_deref(), Some("../elsewhere"));
    assert!(!tree_of(&w).exists());
}

#[test]
fn started_inside_a_linked_worktree_the_first_build_still_creates_the_build_directory_beside_the_main_checkout() {
    let mut w = world();
    let linked = w.root.join("nested/linked");
    branch(&mut w, "mine", &[("mine.txt", "mine\n")]);
    configure_tree(&w, &["mine"], Extra::default());
    git(
        &w,
        &w.clone,
        &[
            "worktree",
            "add",
            "-q",
            "--detach",
            &linked.display().to_string(),
            "main",
        ],
    );
    let result = run_in(&mut w, &linked, &["build"]);
    assert_eq!(result.code, 0, "{}", result.all());
    assert_eq!(git(&w, &tree_of(&w), &["branch", "--show-current"]), "debaser");
    assert_eq!(listed_tree(&w).as_deref(), Some("../clone-debaser"));
}

#[test]
fn with_the_data_directory_outside_the_repository_the_build_directory_still_sits_beside_the_main_checkout() {
    let mut w = world();
    let data = w.root.join("data");
    fs::create_dir(&data).unwrap();
    branch(&mut w, "mine", &[("mine.txt", "mine\n")]);
    configure_tree(&w, &["mine"], Extra::default());
    for file in ["patches.json", "recipe.toml"] {
        fs::write(data.join(file), read(dir_of(&w).join(file))).unwrap();
    }
    rm(&dir_of(&w));
    let with = With {
        env: vec![("DEBASER_DIR".into(), data.display().to_string())],
        ..Default::default()
    };
    let result = run_with(&mut w, with, &["build"]);
    assert_eq!(result.code, 0, "{}", result.all());
    assert_eq!(git(&w, &tree_of(&w), &["branch", "--show-current"]), "debaser");
    let list: Value = serde_json::from_str(&read(data.join("patches.json"))).unwrap();
    assert_eq!(list["tree"], "../clone-debaser");
}
