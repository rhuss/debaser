//! `list` and `status` (without `--fetch`) start at most half the git
//! processes of 0.1.2 for a ten-patch list (FR-016, SC-006, T094).
//!
//! A `git` wrapper first on `PATH` logs each call debaser makes (the test
//! world's own git calls bypass it). The ten patches cover every kind of
//! source: three upstream PRs, an own PR (its head on the fork), two
//! branches of another fork and four own branches pushed to the fork, with
//! rebasing on (`status` then looks at every own branch), after one build.
//!
//! The 0.1.2 counts were taken from the TypeScript build (0.1.3, which
//! reads the repository the same way as 0.1.2) on 2026-12-04 and are kept as
//! constants, so the test still means something once the TypeScript tree is
//! gone (T132). To count them again and check the constants, build a 0.1.x
//! binary with the test hooks from commit `4a26da8` (see `docs/release.md`,
//! "Fixes to 0.1.x during the Rust port") and run
//! `DEBASER_PARITY_REFERENCE=<absolute path> cargo test --test
//! git_process_count -- --include-ignored`.
//!
//! The port is counted twice: with the git on `PATH`, and with that git
//! claiming to be 2.38, the oldest debaser runs with, where `status` checks
//! each patch with its own `merge-tree` (no `merge-tree --stdin` before 2.40).

#[path = "support/mod.rs"]
mod support;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use support::world::{Action, Change, Format, GhAnswer, GitVersion, Invocation, Status, World};

/// Git processes 0.1.3 starts for `list` with the ten patches below.
const LIST_0_1_2: usize = 11;
/// Git processes 0.1.3 starts for `status` with the ten patches below.
const STATUS_0_1_2: usize = 94;

fn change(file: &str) -> Change {
    Change {
        file: Some(file.into()),
        text: Some(format!("{file}\n")),
        ..Default::default()
    }
}

/// `debaser <args>` in the clone without the test hooks; panics unless it
/// exits with 0.
fn ok(w: &World, program: &Path, args: &[&str]) {
    let mut inv = Invocation::new(args);
    inv.hooks = false;
    let out = w
        .run(program, &inv)
        .unwrap_or_else(|e| panic!("debaser {}: {e}", args.join(" ")));
    assert_eq!(
        out.status,
        Status::Code(0),
        "debaser {}:\n{}{}",
        args.join(" "),
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}

fn answer(state: &str, head: Option<&str>) -> GhAnswer {
    GhAnswer {
        state: state.into(),
        title: "a change".into(),
        body: None,
        merge_commit: None,
        head: head.map(String::from),
    }
}

/// The git calls of `list` and of `status` by `program` (a binary reading
/// `format`) for the ten-patch list, after a build; with `git_version`, the
/// git `--version` claims that version.
fn count(program: &Path, format: Format, git_version: Option<&str>) -> (Vec<String>, Vec<String>) {
    let mut w = World::new(format).unwrap_or_else(|e| panic!("the test world: {e}"));
    if let Some(version) = git_version {
        w.apply(&Action::GitVersion(GitVersion {
            version: version.into(),
        }))
        .unwrap();
    }
    for n in 1..=3 {
        w.pull_request("acme/widget", n, &change(&format!("pr{n}.txt")))
            .unwrap();
    }
    w.own_pull_request(4, "mine-pr", &change("mine-pr.txt")).unwrap();
    for name in ["topic-a", "topic-b"] {
        w.fork_branch("other/widget", name, &change(&format!("{name}.txt")))
            .unwrap();
    }
    for n in 1..=4 {
        let name = format!("mine-{n}");
        w.own_branch(&name, "upstream/main", &change(&format!("{name}.txt")))
            .unwrap();
        w.git(&w.clone, &["push", "-q", "origin", &name]).unwrap();
    }
    let mut gh = BTreeMap::new();
    for n in 1..=3 {
        gh.insert(format!("acme/widget#{n}"), answer("OPEN", None));
    }
    gh.insert("acme/widget#4".into(), answer("OPEN", Some("me/widget:mine-pr")));
    w.apply(&Action::StubGh(gh)).unwrap();
    w.use_stub_steps().unwrap();
    let patches = [
        "#1",
        "#2",
        "#3",
        "#4",
        "other/widget:topic-a",
        "other/widget:topic-b",
        "mine-1",
        "mine-2",
        "mine-3",
        "mine-4",
    ];
    for p in patches {
        ok(&w, program, &["add", p, "--description", &format!("about {p}")]);
    }
    ok(&w, program, &["build"]);
    w.log_git_calls().unwrap();
    ok(&w, program, &["list"]);
    let list = w.take_git_calls().unwrap();
    ok(&w, program, &["status"]);
    let status = w.take_git_calls().unwrap();
    (list, status)
}

fn show(what: &str, calls: &[String]) -> String {
    format!("{what}: {} git processes\n  {}", calls.len(), calls.join("\n  "))
}

/// The reference binary named by `DEBASER_PARITY_REFERENCE`, if any.
fn reference() -> Option<PathBuf> {
    let path = PathBuf::from(std::env::var_os("DEBASER_PARITY_REFERENCE").filter(|v| !v.is_empty())?);
    Some(if path.is_absolute() {
        path
    } else {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").join(path)
    })
}

fn at_most_half(git_version: Option<&str>) -> Vec<String> {
    let (list, status) = count(Path::new(env!("CARGO_BIN_EXE_debaser")), Format::V2, git_version);
    eprintln!("{}\n{}", show("list", &list), show("status", &status));
    assert!(
        list.len() * 2 <= LIST_0_1_2,
        "{} (0.1.2: {LIST_0_1_2})",
        show("list", &list)
    );
    assert!(
        status.len() * 2 <= STATUS_0_1_2,
        "{} (0.1.2: {STATUS_0_1_2})",
        show("status", &status)
    );
    status
}

#[test]
fn list_and_status_start_at_most_half_the_git_processes_of_0_1_2() {
    at_most_half(None);
}

#[test]
fn with_git_2_38_status_still_starts_at_most_half_the_git_processes_of_0_1_2() {
    let status = at_most_half(Some("2.38.1"));
    // Without `merge-tree --stdin` (git 2.40) each patch is checked on its own.
    assert!(
        !status.iter().any(|c| c.contains("--stdin")),
        "{}",
        show("status", &status)
    );
    assert!(
        status.iter().filter(|c| c.contains("merge-tree")).count() > 1,
        "{}",
        show("status", &status)
    );
}

#[test]
#[ignore = "needs DEBASER_PARITY_REFERENCE, the TypeScript build: run with --include-ignored"]
fn the_recorded_0_1_2_counts_are_the_reference_binary_s() {
    let program = reference().expect("DEBASER_PARITY_REFERENCE names the TypeScript build");
    let (list, status) = count(&program, Format::V1, None);
    eprintln!("{}\n{}", show("list", &list), show("status", &status));
    assert_eq!((list.len(), status.len()), (LIST_0_1_2, STATUS_0_1_2));
}
