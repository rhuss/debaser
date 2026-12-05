//! Port of `tests/integration/stops.test.ts` (see main.rs).

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use debaser::core::runstate::save_run;
use debaser::timings::{self, Command};
use regex_lite::Regex;
use serde_json::Value;

use crate::common::*;

/// `<path>.prev`, the installed artifact's backup.
fn prev_of(path: &Path) -> PathBuf {
    PathBuf::from(format!("{}.prev", path.display()))
}

fn current_branch(w: &World) -> String {
    git(w, &w.clone, &["branch", "--show-current"])
}

/// The phase the run state is in.
fn phase(w: &World) -> Option<&'static str> {
    state(w).map(|s| s.phase.name())
}

/// A world with the conflicting `left` and `right` in the patch list.
fn conflicted() -> World {
    let mut w = world();
    conflicting(&mut w);
    configure(&w, &["left", "right"], Extra::default());
    w
}

/// Resolves the conflict in `base.txt` and stages it.
fn resolve(w: &World, text: &str) {
    write(&w.clone, &[("base.txt", text)]);
    git(w, &w.clone, &["add", "base.txt"]);
}

#[test]
fn a_conflict_without_a_harness_stops_with_the_files_then_continue_finishes_and_rerere_replays_it() {
    let mut w = conflicted();
    let stopped = run(&mut w, &["build"]);
    assert_eq!(stopped.code, 2, "{}", stopped.all());
    for text in [
        "merge conflict in right",
        "  Conflicts    right: base.txt",
        "debaser continue",
    ] {
        assert!(stopped.out.contains(text), "{text}:\n{}", stopped.out);
    }
    // A ready-to-run agent prompt for the conflict (FR-014).
    let prompt = latest(&w).join("fix-conflict.md");
    assert!(
        Regex::new(r"  Or let an agent do it:\n    cd /\S+ && .*/fix-conflict\.md")
            .unwrap()
            .is_match(&stopped.out),
        "{}",
        stopped.out
    );
    let text = read(&prompt);
    assert!(text.contains("- Patch: right"), "{text}");
    assert!(text.contains("base.txt"), "{text}");
    let merge_head = git(&w, &w.clone, &["rev-parse", "-q", "--verify", "MERGE_HEAD"]);
    assert!(
        Regex::new("^[0-9a-f]{40}$").unwrap().is_match(&merge_head),
        "{merge_head}"
    );
    assert_eq!(phase(&w), Some("merge"));
    assert_eq!(current_branch(&w), "debaser");
    // Still conflicted: continue refuses.
    assert_eq!(run(&mut w, &["continue"]).code, 2);
    resolve(&w, "one\nLEFT and RIGHT\nthree\n");
    let resumed = run(&mut w, &["continue"]);
    assert_eq!(resumed.code, 0, "{}", resumed.all());
    assert!(state(&w).is_none());
    assert_eq!(read(w.clone.join("base.txt")), "one\nLEFT and RIGHT\nthree\n");
    let again = run(&mut w, &["build"]);
    assert_eq!(again.code, 0, "{}", again.all());
    assert_eq!(read(w.clone.join("base.txt")), "one\nLEFT and RIGHT\nthree\n");
    assert_eq!(
        subjects(&w, "upstream/main..HEAD"),
        ["Merge right: about right", "Merge left: about left"]
    );
}

#[test]
fn a_step_failing_only_on_the_custom_branch_stops_with_3_failing_on_upstream_too_stops_with_4() {
    let mut w = world();
    branch(&mut w, "bad", &[("bad.txt", "BROKEN\n")]);
    configure(&w, &["bad"], Extra::default());
    let failed = run(&mut w, &["build"]);
    assert_eq!(failed.code, 3, "{}", failed.all());
    assert!(failed.out.contains("typecheck failed"), "{}", failed.out);
    assert_eq!(state(&w).unwrap().step(), Some("typecheck"));
    assert!(!dir_of(&w).join("work/isolated-upstream").exists());
    // The user fixes it in the tree; continue commits the fix and finishes.
    fs::remove_file(w.clone.join("bad.txt")).unwrap();
    let fixed = run(&mut w, &["continue"]);
    assert_eq!(fixed.code, 0, "{}", fixed.all());
    assert_eq!(
        git(&w, &w.clone, &["log", "-1", "--format=%s"]),
        "debaser: fix typecheck (user)"
    );

    let mut u = world();
    commit(&u, &u.seed, &[("upstream.txt", "BROKEN\n")], "upstream breaks");
    git(&u, &u.seed, &["push", "-q", "origin", "main"]);
    branch_from(&mut u, "fine", &[("fine.txt", "fine\n")], "main");
    configure(&u, &["fine"], Extra::default());
    let broken = run(&mut u, &["build"]);
    assert_eq!(broken.code, 4, "{}", broken.all());
    assert!(broken.out.contains("upstream is broken"), "{}", broken.out);
    assert!(
        broken
            .out
            .contains("  Roll back, then build again once upstream is fixed:\n    debaser rollback\n"),
        "{}",
        broken.out
    );
    assert!(!broken.out.contains("debaser continue"), "{}", broken.out);
}

#[test]
fn the_plain_upstream_rerun_runs_the_earlier_steps_first_so_a_step_needing_their_output_isnt_blamed_on_upstream() {
    let mut w = world();
    branch(&mut w, "bad", &[("bad.flag", "x\n")]);
    let recipe = StubRecipe {
        steps: vec![
            step("install", &["true"]),
            step("native", &["sh", "-c", "touch native.out"]),
            step("test", &["sh", "-c", "test -f native.out && test ! -f bad.flag"]),
        ],
        artifact: None,
        ..stub_recipe()
    };
    configure(&w, &["bad"], Extra::recipe(recipe));
    let failed = run(&mut w, &["build"]);
    assert_eq!(failed.code, 3, "{}", failed.all());
    assert!(!failed.out.contains("upstream is broken"), "{}", failed.out);
    assert!(latest(&w).join("isolated/upstream-native.log").exists());
}

#[test]
fn a_step_that_fails_once_and_passes_when_run_again_is_reported_as_flaky_never_fixed_or_blamed() {
    let mut w = world();
    branch(&mut w, "a", &[("a.txt", "a\n")]);
    let tried = w.root.join("flaky-tried");
    let tried = tried.display();
    let check = format!("test -f \"{tried}\" || {{ touch \"{tried}\"; false; }}");
    configure(&w, &["a"], Extra::recipe(with_step("typecheck", &["sh", "-c", &check])));
    let result = run(&mut w, &["build"]);
    assert_eq!(result.code, 0, "{}", result.all());
    assert_eq!(
        git(
            &w,
            &w.clone,
            &["log", "--first-parent", "--format=%s", "upstream/main..HEAD"]
        ),
        "Merge a: about a"
    );
    assert!(!latest(&w).join("isolated/upstream-typecheck.log").exists());
    assert!(
        result
            .out
            .contains("warning: typecheck failed once and passed when run again; it may be flaky"),
        "{}",
        result.out
    );
    let text = read(latest(&w).join("report.md"));
    assert!(
        text.contains(
            "- typecheck failed once and passed when run again; it may be flaky (log: typecheck-flaky-1.log)"
        ),
        "{text}"
    );
    assert!(text.contains("- typecheck: passed"), "{text}");
    assert!(latest(&w).join("steps/typecheck-flaky-1.log").exists());
    let doc: Value = serde_json::from_str(&read(latest(&w).join("result.json"))).unwrap();
    let typecheck = doc["result"]["steps"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["name"] == "typecheck")
        .unwrap();
    assert_eq!(typecheck["result"], "flaky");
}

#[test]
fn a_stopped_run_is_recorded_once_when_it_finishes() {
    let mut w = conflicted();
    assert_eq!(run(&mut w, &["build"]).code, 2);
    assert!(!timings::history_path(&dir_of(&w)).exists());
    let items: Vec<String> = state(&w).unwrap().timing.items.keys().cloned().collect();
    assert_eq!(items, ["fetch", "merge:left"]);
    resolve(&w, "one\nLEFT and RIGHT\nthree\n");
    assert_eq!(run(&mut w, &["continue"]).code, 0);
    let runs = timings::load_history(&dir_of(&w)).runs;
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].command, Command::Build);
    assert!(!runs[0].partial);
    for key in ["fetch", "merge:left", "merge:right", "step:build"] {
        assert!(runs[0].items.contains_key(key), "{key}: {:?}", runs[0].items);
    }
    // Rolled back instead, the run is no history: only finished runs count.
    let mut v = conflicted();
    assert_eq!(run(&mut v, &["build"]).code, 2);
    assert_eq!(run(&mut v, &["rollback"]).code, 0);
    assert!(!timings::history_path(&dir_of(&v)).exists());
}

#[test]
fn a_successful_run_keeps_the_previous_build_as_prev_a_stopped_run_leaves_the_backups_alone() {
    let mut w = world();
    branch(&mut w, "mine", &[("mine.txt", "mine\n")]);
    configure(&w, &["mine"], Extra::default());
    assert_eq!(run(&mut w, &["build"]).code, 0);
    let first = head(&w);
    let first_artifact = read(install_path(&w));
    git(&w, &w.clone, &["checkout", "-q", "mine"]);
    commit(&w, &w.clone, &[("mine.txt", "mine 2\n")], "change");
    git(&w, &w.clone, &["checkout", "-q", "debaser"]);
    assert_eq!(run(&mut w, &["build"]).code, 0);
    let second = head(&w);
    let second_artifact = read(install_path(&w));
    assert_eq!(git(&w, &w.clone, &["rev-parse", "debaser-prev"]), first);
    assert_eq!(read(prev_of(&install_path(&w))), first_artifact);
    // A stopped run: the backups still name the first build.
    branch(&mut w, "clash", &[("mine.txt", "clash\n")]);
    configure(&w, &["mine", "clash"], Extra::default());
    assert_eq!(run(&mut w, &["build"]).code, 2);
    assert_eq!(current_branch(&w), "debaser");
    assert_eq!(git(&w, &w.clone, &["rev-parse", "debaser-prev"]), first);
    assert_eq!(read(prev_of(&install_path(&w))), first_artifact);
    // Rolling back the stopped run returns to where it started.
    let back = run(&mut w, &["rollback"]);
    assert_eq!(back.code, 0, "{}", back.all());
    assert_eq!(head(&w), second);
    assert_eq!(read(install_path(&w)), second_artifact);
    assert!(state(&w).is_none());
    assert_eq!(git(&w, &w.clone, &["status", "--porcelain"]), "");
    // With no run, rollback restores the backups.
    assert_eq!(run(&mut w, &["rollback"]).code, 0);
    assert_eq!(head(&w), first);
    assert_eq!(read(install_path(&w)), first_artifact);
}

#[test]
fn rolling_back_a_stopped_first_run_returns_to_the_branch_it_started_on() {
    let mut w = conflicted();
    assert_eq!(run(&mut w, &["build"]).code, 2);
    let back = run(&mut w, &["rollback"]);
    assert_eq!(back.code, 0, "{}", back.all());
    assert_eq!(current_branch(&w), "main");
    assert_eq!(git(&w, &w.clone, &["branch", "--list", "debaser"]), "");
    assert!(!install_path(&w).exists());
}

#[test]
fn a_run_that_is_stopped_refuses_another_with_where_it_stopped_and_what_to_run() {
    let mut w = conflicted();
    assert_eq!(run(&mut w, &["build"]).code, 2);
    let plain = run(&mut w, &["build"]);
    assert_eq!(plain.code, 1, "{}", plain.all());
    assert!(
        plain.err.contains(
            "debaser: a run is stopped or in progress; resume it with `continue` or undo it with `rollback`\n"
        ),
        "{}",
        plain.err
    );
    assert!(
        Regex::new(r"\n {2}stopped: while merging right \(2 of 2\), started \S+ ago\n")
            .unwrap()
            .is_match(&plain.err),
        "{}",
        plain.err
    );
    assert!(
        plain.err.contains("  next: debaser continue, or debaser rollback\n"),
        "{}",
        plain.err
    );
}

#[test]
fn continue_after_an_interrupted_step_commits_only_tracked_changes() {
    let mut w = world();
    branch(&mut w, "bad", &[("bad.txt", "BROKEN\n")]);
    configure(&w, &["bad"], Extra::default());
    assert_eq!(run(&mut w, &["build"]).code, 3);
    let mut interrupted = state(&w).unwrap();
    interrupted.stop = None;
    save_run(&dir_of(&w), &interrupted).unwrap();
    write(&w.clone, &[("scratch-notes.md", "mine\n"), ("bad.txt", "fixed\n")]);
    let resumed = run(&mut w, &["continue"]);
    assert_eq!(resumed.code, 0, "{}", resumed.all());
    assert_eq!(
        git(&w, &w.clone, &["show", "--name-only", "--format=", "HEAD"]),
        "bad.txt"
    );
    assert_eq!(git(&w, &w.clone, &["status", "--porcelain"]), "?? scratch-notes.md");
}

#[test]
fn continue_refuses_when_the_custom_branch_is_no_longer_checked_out() {
    let mut w = conflicted();
    assert_eq!(run(&mut w, &["build"]).code, 2);
    git(&w, &w.clone, &["merge", "--abort"]);
    git(&w, &w.clone, &["checkout", "-q", "left"]);
    let left = head(&w);
    let result = run(&mut w, &["continue"]);
    assert_eq!(result.code, 1, "{}", result.all());
    assert!(result.err.contains("debaser is not checked out"), "{}", result.err);
    assert!(result.err.contains("rollback"), "{}", result.err);
    assert_eq!(head(&w), left);
    assert_eq!(current_branch(&w), "left");
}

#[test]
fn a_reset_that_fails_forgets_the_run_and_changes_nothing() {
    let mut w = world();
    upstream_moves(&mut w, &[("new.txt", "upstream\n")]);
    branch(&mut w, "mine", &[("mine.txt", "mine\n")]);
    configure(&w, &["mine"], Extra::default());
    write(&w.clone, &[("new.txt", "untracked and in the way\n")]);
    let start = head(&w);
    let result = run(&mut w, &["build"]);
    assert_eq!(result.code, 1, "{}", result.all());
    assert!(state(&w).is_none());
    assert_eq!(head(&w), start);
    assert_eq!(current_branch(&w), "main");
    assert_eq!(read(w.clone.join("new.txt")), "untracked and in the way\n");
}

#[test]
fn rollback_of_a_stopped_run_keeps_uncommitted_edits_on_another_branch() {
    let mut w = conflicted();
    assert_eq!(run(&mut w, &["build"]).code, 2);
    git(&w, &w.clone, &["merge", "--abort"]);
    git(&w, &w.clone, &["checkout", "-q", "left"]);
    write(&w.clone, &[("base.txt", "my edit\n")]);
    let refused = run(&mut w, &["rollback"]);
    assert_eq!(refused.code, 1, "{}", refused.all());
    assert!(refused.err.contains("left has uncommitted changes"), "{}", refused.err);
    assert_eq!(read(w.clone.join("base.txt")), "my edit\n");
    assert!(state(&w).is_some());
}

/// An install step that counts its runs and fails while `broken` exists.
struct CountedInstall {
    count: PathBuf,
    broken: PathBuf,
}

impl CountedInstall {
    fn runs(&self) -> usize {
        fs::read_to_string(&self.count)
            .map(|t| t.lines().filter(|l| !l.is_empty()).count())
            .unwrap_or(0)
    }
}

/// `configure`s `bad` with the counted install step.
fn counted_install(w: &World) -> CountedInstall {
    let dir = w.root.join("install-count");
    fs::create_dir_all(&dir).unwrap();
    let (count, broken) = (dir.join("count"), dir.join("broken"));
    let script = format!(
        "test ! -f \"{}\" && echo x >> \"{}\"",
        broken.display(),
        count.display()
    );
    configure(w, &["bad"], Extra::recipe(with_step("install", &["sh", "-c", &script])));
    CountedInstall { count, broken }
}

#[test]
fn rollback_reinstalls_dependencies_and_continue_finishes_a_rollback_whose_install_failed() {
    let mut w = world();
    branch(&mut w, "bad", &[("bad.txt", "BROKEN\n")]);
    let start = head(&w);
    let install = counted_install(&w);
    assert_eq!(run(&mut w, &["build"]).code, 3);
    let before = install.runs();
    fs::write(&install.broken, "").unwrap();
    let failed = run(&mut w, &["rollback"]);
    assert_eq!(failed.code, 1, "{}", failed.all());
    assert!(
        failed.err.contains("dependency restore failed after rollback"),
        "{}",
        failed.err
    );
    assert_eq!(phase(&w), Some("rollback"));
    fs::remove_file(&install.broken).unwrap();
    let finished = run(&mut w, &["continue"]);
    assert_eq!(finished.code, 0, "{}", finished.all());
    assert!(state(&w).is_none());
    assert_eq!(head(&w), start);
    assert_eq!(install.runs(), before + 1);
}

#[test]
fn a_rollback_refused_for_uncommitted_changes_leaves_the_stopped_run_to_continue() {
    let mut w = world();
    branch(&mut w, "bad", &[("bad.txt", "BROKEN\n")]);
    counted_install(&w);
    assert_eq!(run(&mut w, &["build"]).code, 3);
    git(&w, &w.clone, &["checkout", "-q", "main"]);
    write(&w.clone, &[("base.txt", "edited\n")]);
    let refused = run(&mut w, &["rollback"]);
    assert_eq!(refused.code, 1, "{}", refused.all());
    assert!(
        refused
            .err
            .contains("has uncommitted changes, and rollback would discard them"),
        "{}",
        refused.err
    );
    let stopped = state(&w).unwrap();
    assert_eq!(stopped.phase.name(), "verify");
    assert_eq!(stopped.stop.map(|s| s.code), Some(3));
    git(&w, &w.clone, &["checkout", "-q", "--", "base.txt"]);
    git(&w, &w.clone, &["checkout", "-q", "debaser"]);
    assert_eq!(run(&mut w, &["continue"]).code, 3);
}

#[test]
fn rollback_to_the_previous_build_reinstalls_dependencies() {
    let mut w = world();
    branch(&mut w, "bad", &[("good.txt", "fine\n")]);
    let install = counted_install(&w);
    assert_eq!(run(&mut w, &["build"]).code, 0);
    let first = head(&w);
    upstream_moves(&mut w, &[("up.txt", "up\n")]);
    assert_eq!(run(&mut w, &["build"]).code, 0);
    let before = install.runs();
    let back = run(&mut w, &["rollback"]);
    assert_eq!(back.code, 0, "{}", back.all());
    assert_eq!(head(&w), first);
    assert_eq!(install.runs(), before + 1);
}

#[test]
fn a_step_that_runs_past_its_timeout_counts_as_failing_rerun_then_on_plain_upstream() {
    let mut w = world();
    branch(&mut w, "slow", &[("slow.txt", "slow\n")]);
    // The TypeScript test slept 30 s and wanted the run done in 20 s; under the
    // parallel load of the test binary a run can take longer than that, so the
    // step sleeps 300 s and the run must end in 150 s: a debaser that waited for
    // the step would take at least 600 s (where `run_with` gives up on it).
    let mut recipe = with_step("typecheck", &["sh", "-c", "test -f slow.txt && sleep 300 || true"]);
    recipe.steps.iter_mut().find(|s| s.name == "typecheck").unwrap().timeout = Some(1.0);
    configure(&w, &["slow"], Extra::recipe(recipe));
    let started = Instant::now();
    let patient = With {
        timeout: Some(600),
        ..Default::default()
    };
    let result = run_with(&mut w, patient, &["build"]);
    assert_eq!(result.code, 3, "{}", result.all());
    assert!(started.elapsed() < Duration::from_secs(150), "{:?}", started.elapsed());
    assert!(read(latest(&w).join("steps/typecheck.log")).contains("timed out"));
    // It passed on plain upstream (no slow.txt there), so a patch is blamed.
    assert!(latest(&w).join("isolated/upstream-typecheck.log").exists());
}

#[test]
fn ctrl_c_sigterm_or_sighup_in_a_step_ends_the_run_with_130_143_or_129_keeps_its_state_and_releases_the_lock() {
    for (signal, code) in [("INT", 130), ("TERM", 143), ("HUP", 129)] {
        let mut w = world();
        branch(&mut w, "mine", &[("mine.txt", "mine\n")]);
        // The step signals its parent, debaser, as a Ctrl-C, a kill or a hangup would.
        let script = format!("kill -{signal} $(ps -o ppid= -p $$); sleep 5");
        configure(&w, &["mine"], Extra::recipe(with_step("test", &["sh", "-c", &script])));
        let result = run(&mut w, &["build"]);
        assert_eq!((signal, result.code), (signal, code), "{}", result.all());
        assert_eq!(phase(&w), Some("verify"), "{signal}");
        assert!(!dir_of(&w).join("lock").exists(), "{signal}");
        // rollback handles the interrupted run (continue would run the signalling step again).
        let back = run(&mut w, &["rollback"]);
        assert_eq!(back.code, 0, "{signal}: {}", back.all());
        assert!(state(&w).is_none(), "{signal}");
    }
}
