//! Port of `tests/integration/build.test.ts` (see main.rs).

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::common::*;

/// The machine-readable result of the latest run: the document inside
/// `result.json`'s v2 envelope, as `build --json` prints it.
fn result_doc(w: &World) -> Value {
    let doc: Value = serde_json::from_str(&read(latest(w).join("result.json"))).unwrap();
    assert_eq!(doc["version"], 2, "{doc}");
    doc["result"].clone()
}

/// The patch of `doc` shown as `display`.
fn patch_of<'a>(doc: &'a Value, display: &str) -> &'a Value {
    doc["patches"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["display"] == display)
        .unwrap_or_else(|| panic!("no patch {display} in {doc}"))
}

/// `<path>.prev`, the installed artifact's backup.
fn prev_of(path: &Path) -> PathBuf {
    PathBuf::from(format!("{}.prev", path.display()))
}

fn sources(stamps: &[Stamp]) -> Vec<&str> {
    stamps.iter().map(|s| s.source.as_str()).collect()
}

fn commits(stamps: &[Stamp]) -> Vec<&str> {
    stamps.iter().map(|s| s.commit.as_str()).collect()
}

/// A `gh` answer with a merge commit.
fn merged(title: &str, merge_commit: &str) -> GhAnswer {
    GhAnswer {
        merge_commit: Some(merge_commit.into()),
        ..gh("MERGED", title)
    }
}

/// A commit on the seed's main pushed as upstream's main.
fn upstream_commit(w: &World, f: Files, message: &str) -> String {
    let sha = commit(w, &w.seed, f, message);
    git(
        w,
        &w.seed,
        &["push", "-q", &w.upstream.display().to_string(), "HEAD:main"],
    );
    sha
}

fn current_branch(w: &World) -> String {
    git(w, &w.clone, &["branch", "--show-current"])
}

fn has_branch(w: &World, name: &str) -> bool {
    !git(w, &w.clone, &["branch", "--list", name]).is_empty()
}

#[test]
fn build_merges_an_own_branch_an_upstream_pr_a_fork_pr_and_a_fork_branch_in_order() {
    let mut w = world();
    let mine = branch(&mut w, "mine", &[("mine.txt", "mine\n")]);
    let pr = pull_request(&mut w, "acme/widget", 1, &[("pr1.txt", "one\n")]);
    let fork_pr = pull_request(&mut w, "other/widget", 2, &[("pr2.txt", "two\n")]);
    let topic = fork_branch(&mut w, "other/widget", "topic", &[("topic.txt", "topic\n")]);
    stub_gh(
        &mut w,
        vec![
            ("acme/widget#1", gh("OPEN", "viewer: one")),
            ("other/widget#2", gh("OPEN", "two")),
        ],
    );
    configure(
        &w,
        &["mine", "#1", "other/widget#2", "other/widget:topic"],
        Extra::default(),
    );
    let before = refs(&w);
    let result = run(&mut w, &["build"]);
    assert!(!result.err.contains("debaser: cannot"), "{}", result.all());
    assert_eq!(result.code, 0, "{}", result.all());
    assert_eq!(current_branch(&w), "debaser");
    assert_eq!(
        subjects(&w, "upstream/main..HEAD"),
        [
            "Merge other/widget:topic: about other/widget:topic",
            "Merge other/widget#2: about other/widget#2",
            "Merge acme/widget#1: about #1",
            "Merge mine: about mine",
        ]
    );
    assert_eq!(
        stamped(&w),
        [
            Stamp::new("mine", &mine, "about mine"),
            Stamp::new("acme/widget#1", &pr, "about #1"),
            Stamp::new("other/widget#2", &fork_pr, "about other/widget#2"),
            Stamp::new("other/widget:topic", &topic, "about other/widget:topic"),
        ]
    );
    assert!(result.out.contains("with 4 patches"), "{}", result.out);
    assert!(state(&w).is_none());
    // Patch branches and upstream are untouched; no remotes were added.
    assert_eq!(refs(&w), before);
    let mut remotes: Vec<String> = git(&w, &w.clone, &["remote"]).lines().map(str::to_string).collect();
    remotes.sort();
    assert_eq!(remotes, ["origin", "upstream"]);
    assert_eq!(git(&w, &w.clone, &["status", "--porcelain"]), "");
    // A report and the machine-readable result.
    assert!(latest(&w).join("report.md").exists());
    let doc = result_doc(&w);
    assert_eq!(doc["version"], 1);
    assert_eq!(doc["command"], "build");
    assert_eq!(doc["outcome"], "success");
    assert_eq!(doc["exitCode"], 0);
    let states: Vec<(String, String)> = doc["patches"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| {
            (
                p["display"].as_str().unwrap().into(),
                p["state"].as_str().unwrap().into(),
            )
        })
        .collect();
    assert_eq!(
        states,
        [
            ("mine".to_string(), "merged".to_string()),
            ("acme/widget#1".into(), "merged".into()),
            ("other/widget#2".into(), "merged".into()),
            ("other/widget:topic".into(), "merged".into()),
        ]
    );
    let topic_doc = patch_of(&doc, "other/widget:topic");
    assert!(topic_doc.get("pr").is_none(), "{topic_doc}");
    assert_eq!(topic_doc["link"], "https://github.com/other/widget/tree/topic");
    let pr_doc = &patch_of(&doc, "acme/widget#1")["pr"];
    assert_eq!(pr_doc["state"], "OPEN");
    assert!(pr_doc["url"].is_string(), "{pr_doc}");
    assert_eq!(pr_doc.as_object().unwrap().len(), 2, "{pr_doc}");
}

#[test]
fn build_refuses_a_dirty_checkout_or_a_stopped_run_and_changes_nothing() {
    use debaser::core::runstate::{Phase, RunState, Start, UpstreamTip, clear_run, save_run};
    let mut w = world();
    branch(&mut w, "mine", &[("mine.txt", "mine\n")]);
    configure(&w, &["mine"], Extra::default());
    write(&w.clone, &[("base.txt", "edited\n")]);
    let dirty = run(&mut w, &["build"]);
    assert_eq!(dirty.code, 1, "{}", dirty.all());
    assert!(dirty.err.contains("uncommitted changes"), "{}", dirty.err);
    assert!(!has_branch(&w, "debaser"));
    git(&w, &w.clone, &["checkout", "--", "base.txt"]);
    // Untracked files don't make it dirty.
    write(&w.clone, &[("notes.md", "mine\n")]);
    let stopped_run = RunState::new(
        debaser::timings::Command::Build,
        "2026-11-04T10:00:00.000Z".into(),
        Start {
            head: head(&w),
            ..Default::default()
        },
        UpstreamTip::default(),
        Phase::Merge { cursor: 0 },
    );
    save_run(&dir_of(&w), &stopped_run).unwrap();
    let stopped = run(&mut w, &["build"]);
    assert_eq!(stopped.code, 1, "{}", stopped.all());
    assert!(stopped.err.contains("`continue`"), "{}", stopped.err);
    assert!(!has_branch(&w, "debaser"));
    clear_run(&dir_of(&w)).unwrap();
    let built = run(&mut w, &["build"]);
    assert_eq!(built.code, 0, "{}", built.all());
    assert_eq!(read(w.clone.join("notes.md")), "mine\n");
}

#[test]
fn a_patch_that_cant_be_fetched_stops_the_run_before_anything_is_reset() {
    let mut w = world();
    no_gh(&mut w);
    configure(&w, &["#99"], Extra::default());
    let start = head(&w);
    let result = run(&mut w, &["build"]);
    assert_eq!(result.code, 1, "{}", result.all());
    assert!(result.err.contains("cannot fetch acme/widget#99"), "{}", result.err);
    assert_eq!(head(&w), start);
    assert!(!has_branch(&w, "debaser"));
    assert!(state(&w).is_none());
}

#[test]
fn merged_and_contained_patches_are_skipped_closed_prs_merged_with_a_warning() {
    let mut w = world();
    let lower = branch(&mut w, "lower", &[("lower.txt", "lower\n")]);
    branch_from(&mut w, "stacked", &[("stacked.txt", "stacked\n")], "lower");
    pull_request(&mut w, "acme/widget", 3, &[("pr3.txt", "three\n")]);
    pull_request(&mut w, "acme/widget", 4, &[("pr4.txt", "four\n")]);
    pull_request(&mut w, "acme/widget", 5, &[("pr5.txt", "five\n")]);
    // #3 landed on upstream main as a squash commit, so its head isn't an ancestor.
    let squash = upstream_commit(&w, &[("pr3.txt", "three\n")], "pr 3 (squashed)");
    stub_gh(
        &mut w,
        vec![
            ("acme/widget#3", merged("merged one", &squash)),
            ("acme/widget#4", gh("CLOSED", "closed one")),
            // Merged per GitHub, but into a commit the fetched main lacks.
            ("acme/widget#5", merged("merged elsewhere", &"0".repeat(40))),
        ],
    );
    configure(&w, &["stacked", "lower", "#3", "#4", "#5"], Extra::default());
    let result = run(&mut w, &["build"]);
    assert_eq!(result.code, 0, "{}", result.all());
    for line in [
        "skipped acme/widget#3: merged upstream, it can be removed from the list",
        "skipped lower: already contained",
        "warning: acme/widget#4",
        "note: acme/widget#5: the PR is merged, but not into the fetched main; merging it",
    ] {
        assert!(result.out.contains(line), "{line}:\n{}", result.out);
    }
    assert_eq!(sources(&stamped(&w)), ["stacked", "acme/widget#4", "acme/widget#5"]);
    assert_eq!(git(&w, &w.clone, &["merge-base", "--is-ancestor", &lower, "HEAD"]), "");
    let doc = result_doc(&w);
    assert_eq!(patch_of(&doc, "acme/widget#3")["state"], "skipped-merged");
    assert_eq!(patch_of(&doc, "lower")["state"], "skipped-contained");
}

#[test]
fn a_pr_merged_on_another_repository_is_still_merged_one_merged_upstream_is_skipped() {
    let mut w = world();
    pull_request(&mut w, "other/widget", 5, &[("pr5.txt", "five\n")]);
    stub_gh(&mut w, vec![("other/widget#5", gh("MERGED", "merged in the fork"))]);
    configure(&w, &["other/widget#5"], Extra::default());
    let result = run(&mut w, &["build"]);
    assert_eq!(result.code, 0, "{}", result.all());
    assert_eq!(sources(&stamped(&w)), ["other/widget#5"]);
}

#[test]
fn the_after_build_command_runs_only_after_a_successful_run() {
    let mut w = world();
    branch(&mut w, "mine", &[("mine.txt", "mine\n")]);
    branch(&mut w, "bad", &[("bad.txt", "BROKEN\n")]);
    let marker = w.root.join("after-ran");
    let recipe = || StubRecipe {
        after_install: Some(vec![
            "sh".into(),
            "-c".into(),
            format!("echo ran >> {}", marker.display()),
        ]),
        ..stub_recipe()
    };
    configure(&w, &["mine"], Extra::recipe(recipe()));
    let first = run(&mut w, &["build"]);
    assert_eq!(first.code, 0, "{}", first.all());
    assert_eq!(read(&marker), "ran\n");
    configure(&w, &["mine", "bad"], Extra::recipe(recipe()));
    let second = run(&mut w, &["build"]);
    assert_eq!(second.code, 3, "{}", second.all());
    assert_eq!(read(&marker), "ran\n");
}

#[test]
fn a_successful_run_keeps_the_previous_build_as_prev() {
    let mut w = world();
    branch(&mut w, "mine", &[("mine.txt", "mine\n")]);
    configure(&w, &["mine"], Extra::default());
    assert_eq!(run(&mut w, &["build"]).code, 0);
    let first = head(&w);
    let first_artifact = read(install_path(&w));
    assert!(!has_branch(&w, "debaser-prev"));
    assert!(!prev_of(&install_path(&w)).exists());
    git(&w, &w.clone, &["checkout", "-q", "mine"]);
    commit(&w, &w.clone, &[("mine.txt", "mine 2\n")], "change");
    git(&w, &w.clone, &["checkout", "-q", "debaser"]);
    assert_eq!(run(&mut w, &["build"]).code, 0);
    let second_artifact = read(install_path(&w));
    assert_ne!(second_artifact, first_artifact);
    assert_eq!(git(&w, &w.clone, &["rev-parse", "debaser-prev"]), first);
    assert_eq!(read(prev_of(&install_path(&w))), first_artifact);
    // With no run, rollback restores the backups.
    let back = run(&mut w, &["rollback"]);
    assert_eq!(back.code, 0, "{}", back.all());
    assert_eq!(head(&w), first);
    assert_eq!(read(install_path(&w)), first_artifact);
    assert_eq!(current_branch(&w), "debaser");
}

#[test]
fn rollback_with_nothing_built_says_so() {
    let mut w = world();
    configure(&w, &[], Extra::default());
    let result = run(&mut w, &["rollback"]);
    assert_eq!(result.code, 1, "{}", result.all());
    assert!(result.err.contains("nothing to roll back to"), "{}", result.err);
}

#[test]
fn build_push_sends_the_custom_branch_to_origin_a_plain_build_never_pushes() {
    let mut w = world();
    branch(&mut w, "mine", &[("mine.txt", "mine\n")]);
    configure(&w, &["mine"], Extra::default());
    let fork = fork(&w);
    assert_eq!(run(&mut w, &["build"]).code, 0);
    assert_eq!(ls_remote(&w, &fork, "debaser"), "");
    let pushed = run(&mut w, &["build", "--push"]);
    assert_eq!(pushed.code, 0, "{}", pushed.all());
    assert!(pushed.out.contains("pushed debaser to origin"), "{}", pushed.out);
    assert!(ls_remote(&w, &fork, "debaser").starts_with(&head(&w)));
    assert_eq!(ls_remote(&w, &w.upstream, "debaser"), "");
}

#[test]
fn build_refuses_a_patch_named_like_a_branch_it_resets_and_push_to_upstream_under_another_name() {
    let mut w = world();
    branch(&mut w, "debaser-prev", &[("prev.txt", "prev\n")]);
    configure(&w, &["debaser-prev"], Extra::default());
    let start = head(&w);
    let taken = run(&mut w, &["build"]);
    assert_eq!(taken.code, 1, "{}", taken.all());
    assert!(
        taken.err.contains("the patch debaser-prev is a branch debaser resets"),
        "{}",
        taken.err
    );
    assert_eq!(head(&w), start);
    assert!(state(&w).is_none());
    branch(&mut w, "mine", &[("mine.txt", "mine\n")]);
    configure(&w, &["mine"], Extra::default());
    // origin pushes to upstream, spelled with a trailing slash.
    let upstream = format!("{}/", w.upstream.display());
    git(&w, &w.clone, &["remote", "set-url", "--push", "origin", &upstream]);
    let pushed = run(&mut w, &["build", "--push"]);
    assert_eq!(pushed.code, 1, "{}", pushed.all());
    assert!(
        pushed.err.contains("--push needs an origin remote of your own"),
        "{}",
        pushed.err
    );
    assert_eq!(ls_remote(&w, &w.upstream, "debaser"), "");
}

#[test]
fn a_custom_branch_checked_out_in_another_worktree_is_refused_before_anything_changes() {
    let mut w = world();
    configure(&w, &[], Extra::default());
    git(&w, &w.clone, &["branch", "debaser", "main"]);
    let elsewhere = w.root.join("wt/elsewhere");
    git(
        &w,
        &w.clone,
        &["worktree", "add", "-q", &elsewhere.display().to_string(), "debaser"],
    );
    let result = run(&mut w, &["build"]);
    assert_eq!(result.code, 1, "{}", result.all());
    assert!(result.err.contains("checked out in another worktree"), "{}", result.err);
    assert!(state(&w).is_none());
}

#[test]
fn reports_latest_follows_the_newest_run_and_only_ten_runs_and_ten_rollback_logs_are_kept() {
    use debaser::report::report::{link_latest, prune};
    let w = world();
    let reports = w.root.join("reports");
    let mut names: Vec<String> = (0..12).map(|i| format!("20261104-1000{i:02}")).collect();
    names.push("20261104-100011-2".into());
    let rollbacks: Vec<String> = (0..11).map(|i| format!("rollback-20261104-1100{i:02}")).collect();
    for name in names.iter().chain(&rollbacks) {
        fs::create_dir_all(reports.join(name)).unwrap();
    }
    link_latest(&reports, &reports.join("20261104-100011-2")).unwrap();
    link_latest(&reports, &reports.join("20261104-100011-2")).unwrap();
    prune(&reports, 10);
    assert_eq!(
        fs::read_link(reports.join("latest")).unwrap(),
        PathBuf::from("20261104-100011-2")
    );
    let mut left: Vec<String> = fs::read_dir(&reports)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    left.sort();
    let mut want: Vec<String> = names[3..].iter().chain(&rollbacks[1..]).cloned().collect();
    want.push("latest".into());
    want.sort();
    assert_eq!(left, want);
}

#[test]
fn an_own_branch_behind_its_pushed_copy_uses_the_pushed_one_a_diverged_one_uses_local_with_a_warning() {
    let mut w = world();
    let clone = w.clone.clone();
    branch(&mut w, "behind", &[("behind.txt", "1\n")]);
    git(&w, &clone, &["push", "-q", "origin", "behind"]);
    git(&w, &clone, &["checkout", "-q", "behind"]);
    let ahead = commit(&w, &clone, &[("behind.txt", "2\n")], "change");
    git(&w, &clone, &["push", "-q", "origin", "behind"]);
    git(&w, &clone, &["reset", "-q", "--hard", "HEAD^"]);
    branch(&mut w, "diverged", &[("diverged.txt", "1\n")]);
    git(&w, &clone, &["push", "-q", "origin", "diverged"]);
    git(&w, &clone, &["checkout", "-q", "diverged"]);
    commit(&w, &clone, &[("diverged.txt", "pushed\n")], "change");
    git(&w, &clone, &["push", "-q", "-f", "origin", "diverged"]);
    git(&w, &clone, &["reset", "-q", "--hard", "HEAD^"]);
    let local = commit(&w, &clone, &[("diverged.txt", "local\n")], "change");
    git(&w, &clone, &["checkout", "-q", "main"]);
    configure(&w, &["behind", "diverged"], Extra::default());
    let result = run(&mut w, &["build"]);
    assert_eq!(result.code, 0, "{}", result.all());
    assert!(
        result
            .out
            .contains("note: behind: local branch is behind origin/behind; using origin/behind"),
        "{}",
        result.out
    );
    assert!(
        result
            .out
            .contains("warning: diverged: diverged from origin/diverged; using the local copy (1 local-only commit)\n"),
        "{}",
        result.out
    );
    assert_eq!(commits(&stamped(&w)), [ahead.as_str(), local.as_str()]);
}

#[test]
fn a_build_after_a_rebase_whose_push_is_pending_notes_it_instead_of_warning_about_divergence() {
    let mut w = world();
    branch(&mut w, "mine", &[("mine.txt", "mine\n")]);
    git(&w, &w.clone, &["push", "-q", "origin", "mine"]);
    upstream_moves(&mut w, &[("up.txt", "up\n")]);
    configure_own(&w, &["mine"], Extra::default());
    let rebased = run_with(&mut w, With::answers(&["n"]), &["rebase"]);
    assert_eq!(rebased.code, 0, "{}", rebased.all());
    let built = run_with(&mut w, With::answers(&["n"]), &["build"]);
    assert!(
        built
            .out
            .contains("note: mine: rebased earlier, push pending; using the local branch"),
        "{}",
        built.out
    );
    assert!(!built.out.contains("have diverged"), "{}", built.out);
}

#[test]
fn a_branch_origin_moved_after_debasers_rebase_keeps_the_diverged_warning() {
    let mut w = world();
    let old = branch(&mut w, "mine", &[("mine.txt", "mine\n")]);
    git(&w, &w.clone, &["push", "-q", "origin", "mine"]);
    upstream_moves(&mut w, &[("up.txt", "up\n")]);
    configure_own(&w, &["mine"], Extra::default());
    let rebased = run_with(&mut w, With::answers(&["n"]), &["rebase"]);
    assert_eq!(rebased.code, 0, "{}", rebased.all());
    // Someone pushes another commit to origin/mine: no longer debaser's pending push.
    let other = git(
        &w,
        &w.clone,
        &[
            "commit-tree",
            &format!("{old}^{{tree}}"),
            "-p",
            &old,
            "-m",
            "pushed elsewhere",
        ],
    );
    git(
        &w,
        &w.clone,
        &["push", "-q", "-f", "origin", &format!("{other}:refs/heads/mine")],
    );
    let built = run_with(&mut w, With::answers(&["n"]), &["build"]);
    assert!(
        built
            .out
            .contains("warning: mine: diverged from origin/mine; using the local copy ("),
        "{}",
        built.out
    );
    assert!(
        !built.out.contains("push pending; using the local branch"),
        "{}",
        built.out
    );
}

#[test]
fn an_own_branch_known_only_from_a_stale_origin_copy_stops_instead_of_building_the_old_commit() {
    let mut w = world();
    branch(&mut w, "gone", &[("gone.txt", "gone\n")]);
    git(&w, &w.clone, &["push", "-q", "origin", "gone"]);
    git(&w, &w.clone, &["branch", "-q", "-D", "gone"]);
    // Deleted on origin; the clone still has refs/remotes/origin/gone.
    git(&w, &fork(&w), &["update-ref", "-d", "refs/heads/gone"]);
    configure(&w, &["gone"], Extra::default());
    let result = run(&mut w, &["build"]);
    assert_eq!(result.code, 1, "{}", result.all());
    assert!(
        result.err.contains("cannot fetch origin/gone for gone"),
        "{}",
        result.err
    );
    assert!(state(&w).is_none());
}

#[test]
fn build_continue_and_rollback_refuse_while_another_command_holds_the_lock_which_a_throwing_command_releases() {
    let mut w = world();
    branch(&mut w, "mine", &[("mine.txt", "mine\n")]);
    configure(&w, &["mine"], Extra::default());
    // Another live process (this test) holds the lock.
    let pid = std::process::id();
    let lock = dir_of(&w).join("lock");
    fs::write(
        &lock,
        json!({ "pid": pid, "command": "build", "startedAt": "2026-11-04T10:00:00Z" }).to_string(),
    )
    .unwrap();
    for verb in ["build", "continue", "rollback"] {
        let refused = run(&mut w, &[verb]);
        assert_eq!(refused.code, 1, "{verb}: {}", refused.all());
        let held = format!("another debaser command is running in this checkout: build (pid {pid}");
        assert!(refused.err.contains(&held), "{verb}: {}", refused.err);
    }
    // Read-only commands take no lock.
    assert_eq!(run(&mut w, &["list"]).code, 0);
    fs::remove_file(&lock).unwrap();
    // A command that throws (nothing to continue) leaves no lock behind.
    assert_eq!(run(&mut w, &["continue"]).code, 1);
    assert!(!lock.exists());
    drop(debaser::core::lock::acquire(&dir_of(&w), "test", "2026-11-04T10:00:00.000Z").unwrap());
    assert_eq!(run(&mut w, &["build"]).code, 0);
    assert!(!lock.exists());
}

#[test]
fn a_build_with_no_live_patches_builds_plain_upstream() {
    let mut w = world();
    configure(&w, &[], Extra::default());
    let result = run(&mut w, &["build"]);
    assert_eq!(result.code, 0, "{}", result.all());
    assert_eq!(head(&w), git(&w, &w.clone, &["rev-parse", "upstream/main"]));
    assert_eq!(read(install_path(&w)), "");
    assert!(result.out.contains("with 0 patches"), "{}", result.out);
}

#[test]
fn build_steps_see_the_patch_list_the_fork_url_and_the_integration_commit_and_a_manifest() {
    let mut w = world();
    let mine = branch(&mut w, "mine", &[("mine.txt", "mine\n")]);
    let seen = w.root.join("seen-env");
    let mut recipe = stub_recipe();
    recipe.steps.push(step(
        "stamp",
        &[
            "sh",
            "-c",
            &format!(
                "printf '%s\\n%s\\n%s\\n%s\\n' \"$DEBASER_PATCHES\" \"$DEBASER_FORK_URL\" \"$DEBASER_COMMIT\" \"$DEBASER_MANIFEST\" > {}",
                seen.display()
            ),
        ],
    ));
    configure(&w, &["mine"], Extra::recipe(recipe));
    let result = run(&mut w, &["build"]);
    assert_eq!(result.code, 0, "{}", result.all());
    let text = read(&seen);
    let lines: Vec<&str> = text.trim_end().split('\n').collect();
    let [patches, fork_url, commit_sha, manifest] = lines[..] else {
        panic!("{text}");
    };
    let fork = fork(&w).display().to_string();
    assert_eq!(
        serde_json::from_str::<Value>(patches).unwrap(),
        json!([{ "source": { "kind": "branch", "name": "mine" }, "display": "mine", "commit": mine }])
    );
    assert_eq!(fork_url, fork);
    assert_eq!(commit_sha, head(&w));
    assert_eq!(manifest, dir_of(&w).join("manifest.json").display().to_string());
    // The manifest is v2: `upstream.commit`, `fork_url` and `pinned` (data-model.md).
    let doc: Value = serde_json::from_str(&read(manifest)).unwrap();
    assert_eq!(doc["version"], 2, "{doc}");
    assert_eq!(
        doc["upstream"],
        json!({ "repo": "acme/widget", "branch": "main", "commit": git(&w, &w.clone, &["rev-parse", "upstream/main"]) })
    );
    assert_eq!(doc["commit"], head(&w));
    assert_eq!(doc["fork_url"], fork);
    assert_eq!(
        doc["patches"],
        json!([{ "source": { "kind": "branch", "name": "mine" }, "display": "mine", "commit": mine, "pinned": false }])
    );
}

#[test]
fn build_json_prints_the_machine_readable_result() {
    let mut w = world();
    branch(&mut w, "mine", &[("mine.txt", "mine\n")]);
    configure(&w, &["mine"], Extra::default());
    let result = run(&mut w, &["build", "--json"]);
    assert_eq!(result.code, 0, "{}", result.all());
    let parsed: Value = serde_json::from_str(&result.out).unwrap();
    assert_eq!(parsed, result_doc(&w));
    assert_eq!(parsed["command"], "build");
    assert_eq!(parsed["outcome"], "success");
    assert_eq!(parsed["exitCode"], 0);
    let installed = fs::canonicalize(install_path(&w)).unwrap();
    assert_eq!(
        parsed["artifact"],
        json!({ "installed": installed.display().to_string(), "previous": null })
    );
    let first = &parsed["patches"][0];
    assert_eq!(
        (&first["display"], &first["state"], &first["acceptance"]),
        (&json!("mine"), &json!("merged"), &json!("none"))
    );
    let steps: Vec<String> = parsed["steps"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| format!("{}:{}", s["name"].as_str().unwrap(), s["result"].as_str().unwrap()))
        .collect();
    assert_eq!(steps, ["install:pass", "typecheck:pass", "test:pass", "build:pass"]);
}

#[test]
fn a_pinned_patch_merges_exactly_its_pinned_commit() {
    let mut w = world();
    let first = branch(&mut w, "mine", &[("mine.txt", "1\n")]);
    git(&w, &w.clone, &["checkout", "-q", "mine"]);
    commit(&w, &w.clone, &[("mine.txt", "2\n")], "change");
    git(&w, &w.clone, &["checkout", "-q", "main"]);
    configure(&w, &["mine"], Extra::default().patch("mine", json!({ "pin": first })));
    let result = run(&mut w, &["build"]);
    assert_eq!(result.code, 0, "{}", result.all());
    assert_eq!(commits(&stamped(&w)), [first.as_str()]);
}

#[test]
fn no_matching_recipe_stops_with_the_recipes_debaser_has() {
    let mut w = world();
    configure(
        &w,
        &[],
        Extra {
            recipe: None,
            ..Default::default()
        },
    );
    let result = run(&mut w, &["build"]);
    assert_eq!(result.code, 1, "{}", result.all());
    assert!(
        result
            .err
            .contains("no recipe matches this project; debaser has bun-ts, rust-cargo"),
        "{}",
        result.err
    );
    assert!(state(&w).is_none());
    assert!(!has_branch(&w, "debaser"));
}

#[test]
fn a_failed_push_of_the_integration_branch_ends_with_1_and_the_result_says_so() {
    let mut w = world();
    branch(&mut w, "mine", &[("mine.txt", "mine\n")]);
    configure(&w, &["mine"], Extra::default());
    let nowhere = w.root.join("nowhere/missing.git").display().to_string();
    git(&w, &w.clone, &["remote", "set-url", "--push", "origin", &nowhere]);
    let result = run(&mut w, &["build", "--push", "--json"]);
    assert_eq!(result.code, 1, "{}", result.all());
    let printed: Value = serde_json::from_str(&result.out).unwrap();
    assert_eq!(
        (&printed["outcome"], &printed["exitCode"]),
        (&json!("failed"), &json!(1))
    );
    let doc = result_doc(&w);
    assert_eq!((&doc["outcome"], &doc["exitCode"]), (&json!("failed"), &json!(1)));
    let report = read(latest(&w).join("report.md"));
    assert!(
        report.contains("Result: failed (exit 1): the push of debaser to origin failed"),
        "{report}"
    );
}

#[test]
fn push_is_refused_when_any_of_origins_push_urls_is_upstream() {
    let mut w = world();
    branch(&mut w, "mine", &[("mine.txt", "mine\n")]);
    configure(&w, &["mine"], Extra::default());
    let fork = fork(&w).display().to_string();
    let upstream = format!("file://{}", w.upstream.display());
    git(&w, &w.clone, &["remote", "set-url", "--add", "--push", "origin", &fork]);
    git(
        &w,
        &w.clone,
        &["remote", "set-url", "--add", "--push", "origin", &upstream],
    );
    let pushed = run(&mut w, &["build", "--push"]);
    assert_eq!(pushed.code, 1, "{}", pushed.all());
    assert!(
        pushed.err.contains("--push needs an origin remote of your own"),
        "{}",
        pushed.err
    );
    assert_eq!(ls_remote(&w, &w.upstream, "debaser"), "");
}

#[test]
fn without_gh_a_pr_is_still_merged_with_a_warning_that_its_state_is_unknown() {
    let mut w = world();
    pull_request(&mut w, "acme/widget", 3, &[("pr3.txt", "three\n")]);
    no_gh(&mut w);
    configure(&w, &["#3"], Extra::default());
    let result = run(&mut w, &["build"]);
    assert_eq!(result.code, 0, "{}", result.all());
    assert!(
        result
            .all()
            .contains("gh could not tell the PR's state (is gh installed and signed in?)"),
        "{}",
        result.all()
    );
    assert!(read(latest(&w).join("report.md")).contains("gh could not tell the PR's state"));
}

#[test]
fn the_install_step_runs_when_nothing_is_installed_or_a_trigger_file_changed_and_is_skipped_otherwise() {
    let mut w = world();
    branch(&mut w, "mine", &[("mine.txt", "mine\n")]);
    let count = w.root.join("installs");
    let mut recipe = with_step(
        "install",
        &[
            "sh",
            "-c",
            &format!("touch installed.marker; echo x >> \"{}\"", count.display()),
        ],
    );
    recipe.dependencies = Some(DependenciesSpec {
        step: "install".into(),
        when_changed: vec!["package.json".into()],
        marker: Some("installed.marker".into()),
    });
    configure(&w, &["mine"], Extra::recipe(recipe));
    assert_eq!(run(&mut w, &["build"]).code, 0);
    assert_eq!(read(&count), "x\n");
    // Installed, and package.json unchanged: skipped.
    assert_eq!(run(&mut w, &["build"]).code, 0);
    assert_eq!(read(&count), "x\n");
    // Upstream changes a trigger file: installed again.
    upstream_commit(&w, &[("package.json", "{\"name\":\"widget\"}\n")], "deps change");
    assert_eq!(run(&mut w, &["build"]).code, 0);
    assert_eq!(read(&count), "x\nx\n");
}

#[test]
fn a_pinned_pr_merged_upstream_by_squash_is_still_merged_at_its_pin_and_survives_its_source_going_away() {
    let mut w = world();
    let pinned = pull_request(&mut w, "acme/widget", 3, &[("pr3.txt", "three\n")]);
    let squash = upstream_commit(&w, &[("pr3.txt", "three\n")], "pr 3 (squashed)");
    stub_gh(&mut w, vec![("acme/widget#3", merged("merged one", &squash))]);
    configure(&w, &["#3"], Extra::default().patch("#3", json!({ "pin": pinned })));
    let first = run(&mut w, &["build"]);
    assert_eq!(first.code, 0, "{}", first.all());
    assert_eq!(commits(&stamped(&w)), [pinned.as_str()]);
    let report = read(latest(&w).join("report.md"));
    assert!(
        report.contains("doesn't contain the pinned commit, so merging it"),
        "{report}"
    );
    // The PR ref is gone upstream; the pinned commit is still known.
    git(
        &w,
        &w.seed,
        &["push", "-q", &w.upstream.display().to_string(), ":refs/pull/3/head"],
    );
    let again = run(&mut w, &["build"]);
    assert_eq!(again.code, 0, "{}", again.all());
    assert!(again.all().contains("using the pinned commit"), "{}", again.all());
    assert_eq!(commits(&stamped(&w)), [pinned.as_str()]);
}

#[test]
fn an_absolute_artifact_install_path_is_used_as_is() {
    let mut w = world();
    let target = w.root.join("install/bin/widget");
    branch(&mut w, "mine", &[("mine.txt", "mine\n")]);
    let recipe = StubRecipe {
        artifact: Some(ArtifactSpec {
            path: "out/build".into(),
            install_to: target.display().to_string(),
        }),
        ..stub_recipe()
    };
    configure(&w, &["mine"], Extra::recipe(recipe));
    let result = run(&mut w, &["build"]);
    assert_eq!(result.code, 0, "{}", result.all());
    assert_eq!(sources(&stamped_at(&target)), ["mine"]);
}

/// Spec 013, FR-008: without a terminal a build whose pushes are refused
/// prints the details: each refusal with its reason, log and `debaser push
/// <b>`, the build branch's failure with its log, the move once (in the
/// own-branch block), and `report.md` names each push.
#[test]
fn refused_pushes_are_listed_in_the_details_with_debaser_push_and_each_move_once() {
    let mut w = refusing_world();
    let result = run(&mut w, &["build", "--rebase", "all", "--push"]);
    assert_eq!(result.code, 1, "{}", result.all());
    let out = &result.out;
    let report = fs::canonicalize(latest(&w)).unwrap();
    let log = report.join("rebase/two-push.log");
    assert!(
        out.contains(&format!(
            "  push of two refused: ! [remote rejected] {} -> two (pre-receive hook declined) ({})\n  retry: debaser push two\n",
            tip(&w, "two").unwrap(),
            log.display()
        )),
        "{out}"
    );
    assert!(
        out.contains(&format!(
            "push of debaser to origin failed: ! [remote rejected] debaser -> debaser (pre-receive hook declined) ({})\n  retry: debaser push debaser\n",
            report.join("push.log").display()
        )),
        "{out}"
    );
    assert!(read(report.join("push.log")).contains("refused for the test"));
    assert!(!out.contains("took origin's copy of"), "{out}");
    assert_eq!(out.matches("    one: took origin's copy (").count(), 1, "{out}");
    assert!(!out.contains("git push --force-with-lease="), "{out}");
    let md = read(report.join("report.md"));
    assert!(md.contains("\n## Pushes\n\n- push of two refused: "), "{md}");
    assert!(md.contains("retry: `debaser push two`"), "{md}");
    assert!(md.contains("- push of debaser to origin failed: "), "{md}");
    // The build branch waits for a push.
    assert_eq!(
        try_git(&w, &w.clone, &["rev-parse", "refs/debaser/unpushed_build"]),
        tip(&w, "debaser")
    );
}
