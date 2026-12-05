//! Port of `tests/integration/order.test.ts` and `order-perf.test.ts` (see
//! main.rs).
//!
//! The `patches-*` parity scenarios compare `add --after|--before`, `move`
//! and `move --propose` output byte for byte. The tests here check the patch
//! list file, the refs and objects a refusal or a proposal must leave alone,
//! the run lock, the end of input on a terminal, and states only a build or a
//! hand-written report can make.
//!
//! On a terminal (`With::answers`) every answer is typed after 400 ms of
//! quiet output, so an answer can arrive before its question when debaser's
//! git work pauses that long; the terminal keeps it until the question reads
//! it. A Ctrl-D typed at the start of a line is the end of input.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use debaser::core::patchlist::{self, PatchList, Source};
use debaser::plugins::sources::parse::{display, private_ref};
use regex_lite::Regex;
use serde_json::{Value, json};

use crate::common::*;

/// The end of input, typed at the start of a line.
const EOF: &str = "\x04";

fn load(w: &World) -> PatchList {
    patchlist::load(&dir_of(w)).unwrap().expect("a patch list")
}

/// The patch list's displays, in merge order.
fn order(w: &World) -> Vec<String> {
    load(w).patches.iter().map(|p| display(&p.source)).collect()
}

/// The patch list file's bytes, to check a refusal wrote nothing.
fn bytes(w: &World) -> String {
    read(dir_of(w).join("patches.json"))
}

/// Whether `pattern` (multi-line mode) matches somewhere in `text`.
fn matches(text: &str, pattern: &str) -> bool {
    Regex::new(&format!("(?m){pattern}")).unwrap().is_match(text)
}

/// `text` without terminal escape sequences (colors and links).
fn plain(text: &str) -> String {
    Regex::new(r"\x1b\[[0-9;?]*[A-Za-z]|\x1b\][^\x07\x1b]*(\x07|\x1b\\)")
        .unwrap()
        .replace_all(text, "")
        .into_owned()
}

/// A world with `n` upstream PRs (#101, #102, ...), each changing its own
/// file, configured in that order; with their displays.
fn with_prs(n: u32) -> (World, Vec<String>) {
    let mut w = world();
    let numbers: Vec<u32> = (101..101 + n).collect();
    for number in &numbers {
        let (file, text) = (format!("pr{number}.txt"), format!("{number}\n"));
        pull_request(&mut w, UPSTREAM_REPO, *number, &[(&file, &text)]);
    }
    let args: Vec<String> = numbers.iter().map(|n| format!("#{n}")).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    configure(&w, &args, Extra::default());
    let shown = numbers.iter().map(|n| format!("{UPSTREAM_REPO}#{n}")).collect();
    (w, shown)
}

/// Runs `f` while a thread reads the run lock every 20 ms; the commands seen
/// holding it.
fn watching_lock<T>(lock: PathBuf, f: impl FnOnce() -> T) -> (T, BTreeSet<String>) {
    let stop = Arc::new(AtomicBool::new(false));
    let seen = Arc::new(Mutex::new(BTreeSet::new()));
    let watcher = {
        let (stop, seen) = (stop.clone(), seen.clone());
        std::thread::spawn(move || {
            while !stop.load(Ordering::Relaxed) {
                if let Ok(text) = fs::read_to_string(&lock)
                    && let Ok(held) = serde_json::from_str::<Value>(&text)
                    && let Some(command) = held["command"].as_str()
                {
                    seen.lock().unwrap().insert(command.to_string());
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        })
    };
    let result = f();
    stop.store(true, Ordering::Relaxed);
    watcher.join().unwrap();
    let seen = seen.lock().unwrap().clone();
    (result, seen)
}

/// How often `needle` occurs in `text`.
fn count(text: &str, needle: &str) -> usize {
    text.matches(needle).count()
}

/// `parity:patches-move` compares the output; the file is checked here.
#[test]
fn a_move_that_keeps_the_order_says_so_and_leaves_the_patch_list_untouched() {
    let (mut w, _) = with_prs(3);
    let path = dir_of(&w).join("patches.json");
    let was = bytes(&w);
    let mtime = fs::metadata(&path).unwrap().modified().unwrap();
    let same = run(&mut w, &["move", "2", "--after", "1"]);
    assert_eq!(same.code, 0, "{}", same.all());
    assert_eq!(same.out, "the order is unchanged\n");
    assert_eq!(bytes(&w), was);
    assert_eq!(fs::metadata(&path).unwrap().modified().unwrap(), mtime);
}

/// `parity:patches-empty` runs the same commands on a list with one patch.
#[test]
fn move_with_fewer_than_two_patches_has_nothing_to_reorder_without_a_patch_list_it_is_refused() {
    let (mut w, _) = with_prs(1);
    for args in [&["1", "--after", "1"][..], &[], &["--propose"]] {
        let mut all = vec!["move"];
        all.extend_from_slice(args);
        let r = run(&mut w, &all);
        assert_eq!(r.code, 0, "{args:?}: {}", r.all());
        assert_eq!(r.out, "nothing to reorder\n", "{args:?}");
    }
    let none = run(&mut world(), &["move", "1", "--after", "2"]);
    assert_eq!(none.code, 1);
    assert!(none.err.contains("there is no patch list yet"), "{}", none.err);
}

/// `parity:patches-while-stopped` compares the refusals off a terminal; here
/// they come on one, and no object is written.
#[test]
fn reordering_is_refused_while_a_run_is_stopped_changing_nothing_plain_add_and_remove_behave_as_before() {
    let mut w = world();
    conflicting(&mut w);
    configure(&w, &["left", "right"], Extra::default());
    assert_eq!(run(&mut w, &["build"]).code, 2);
    let was = bytes(&w);
    let objects = git(&w, &w.clone, &["count-objects", "-v"]);
    for args in [
        &["move", "1", "--after", "2"][..],
        &["move", "--propose"],
        &["move"],
        &["add", "other", "Other", "--after", "1"],
    ] {
        let r = run_with(&mut w, With::answers(&["1"]), args);
        assert_eq!(r.code, 1, "{args:?}: {}", r.out);
        assert!(r.out.contains("a run is stopped or in progress"), "{args:?}: {}", r.out);
        assert!(r.out.contains("stopped: while merging right"), "{args:?}: {}", r.out);
        assert!(
            r.out.contains("debaser continue, or debaser rollback"),
            "{args:?}: {}",
            r.out
        );
        assert_eq!(bytes(&w), was);
        // Refused before any merge test: not even an unreachable object was written (US5-3).
        assert_eq!(git(&w, &w.clone, &["count-objects", "-v"]), objects);
    }
    assert_eq!(run(&mut w, &["add", "other", "Other"]).code, 0);
    assert_eq!(run(&mut w, &["remove", "other", "--reason", "not needed"]).code, 0);
    assert_eq!(order(&w), ["left", "right"]);
}

#[test]
fn reordering_is_refused_while_another_debaser_process_holds_the_run_lock() {
    let (mut w, _) = with_prs(2);
    let was = bytes(&w);
    // A live process other than the debaser child: the test itself.
    fs::write(
        dir_of(&w).join("lock"),
        json!({ "pid": std::process::id(), "command": "build", "startedAt": "x" }).to_string(),
    )
    .unwrap();
    for args in [
        &["move", "1", "--after", "2"][..],
        &["move", "--propose"],
        &["add", "#110", "Ten", "--before", "1"],
    ] {
        let r = run(&mut w, args);
        assert_eq!(r.code, 1, "{args:?}: {}", r.all());
        assert!(
            r.err
                .contains("another debaser command is running in this checkout: build"),
            "{args:?}: {}",
            r.err
        );
    }
    assert_eq!(bytes(&w), was);
}

#[test]
fn after_a_reorder_build_notes_once_that_recorded_resolutions_may_not_apply_until_a_build_with_the_new_order_succeeds()
{
    let mut w = world();
    branch(&mut w, "a", &[("a.txt", "a\n")]);
    branch(&mut w, "b", &[("b.txt", "b\n")]);
    configure(&w, &["a", "b"], Extra::default());
    let note =
        "note: the merge order changed since the last successful build; recorded conflict resolutions may not apply";
    let first = run(&mut w, &["build"]);
    assert_eq!(first.code, 0, "{}", first.all());
    assert!(!first.err.contains(note), "{}", first.err);
    assert_eq!(run(&mut w, &["move", "b", "--before", "a"]).code, 0);
    let changed = run(&mut w, &["build"]);
    assert_eq!(changed.code, 0, "{}", changed.all());
    assert_eq!(count(&changed.err, note), 1, "{}", changed.err);
    let again = run(&mut w, &["build"]);
    assert_eq!(again.code, 0, "{}", again.all());
    assert!(!again.err.contains(note), "{}", again.err);
}

/// `parity:patches-move-interactive` compares the terminal output. The
/// TypeScript test checked the lock at each question; here a thread watches
/// the lock during the whole session.
#[test]
fn interactive_move_asks_which_patch_and_where_prints_the_list_after_each_move_and_saves_once_at_the_end() {
    let (mut w, shown) = with_prs(4);
    let [a, b, c, d] = [
        shown[0].as_str(),
        shown[1].as_str(),
        shown[2].as_str(),
        shown[3].as_str(),
    ];
    let lock = dir_of(&w).join("lock");
    let (r, holders) = watching_lock(lock, || run_with(&mut w, With::answers(&["4", "1", "n"]), &["move"]));
    assert_eq!(r.code, 0, "{}", r.out);
    // Every question is asked while this command holds the run lock (FR-023).
    assert_eq!(holders, BTreeSet::from(["move".to_string()]));
    let out = plain(&r.out);
    let questions = [
        "Move which patch? (1-4, Enter to finish) ",
        "To which position? (1-4) ",
        "Move another patch? [y/N] ",
    ];
    for question in questions {
        assert_eq!(count(&out, question), 1, "{question}: {out}");
    }
    let at: Vec<usize> = questions.iter().map(|q| out.find(q).unwrap()).collect();
    assert!(at.is_sorted(), "{out}");
    // The list first, then again after the move with the moved patch marked.
    assert!(
        matches(&out, r"(?s)^1 +acme/widget#101 .*^>1 +acme/widget#104 "),
        "{out}"
    );
    assert_eq!(order(&w), [d, a, b, c]);
    // y or yes in any case continues; anything else ends.
    let again = run_with(
        &mut w,
        With::answers(&["1", "4", "YES", "1", "2", "y", "2", "2", "no"]),
        &["move"],
    );
    assert_eq!(again.code, 0, "{}", again.out);
    assert_eq!(order(&w), [b, a, c, d]);
}

/// The same answers as the third run of `parity:patches-move-interactive`.
#[test]
fn interactive_move_re_asks_invalid_answers_with_the_range_and_trims_answers() {
    let (mut w, shown) = with_prs(4);
    let [a, b, c, d] = [
        shown[0].as_str(),
        shown[1].as_str(),
        shown[2].as_str(),
        shown[3].as_str(),
    ];
    let r = run_with(
        &mut w,
        With::answers(&["0", "9", "x", " 2 ", "", "5", "3", "n"]),
        &["move"],
    );
    assert_eq!(r.code, 0, "{}", r.out);
    let out = plain(&r.out);
    assert_eq!(count(&out, "answer a number from 1 to 4"), 5, "{out}");
    assert_eq!(count(&out, "Move which patch?"), 4, "{out}");
    assert_eq!(count(&out, "To which position?"), 3, "{out}");
    assert_eq!(order(&w), [a, c, b, d]);
}

#[test]
fn an_empty_answer_to_the_patch_question_ends_the_session_and_saves_the_moves_made_so_far() {
    let (mut w, shown) = with_prs(3);
    let [a, b, c] = [shown[0].as_str(), shown[1].as_str(), shown[2].as_str()];
    let r = run_with(&mut w, With::answers(&["3", "1", "y", ""]), &["move"]);
    assert_eq!(r.code, 0, "{}", r.out);
    assert_eq!(order(&w), [c, a, b]);
    // Ending at once changes nothing.
    let was = bytes(&w);
    let none = run_with(&mut w, With::answers(&[""]), &["move"]);
    assert_eq!(none.code, 0, "{}", none.out);
    assert!(plain(&none.out).ends_with("the order is unchanged\n"), "{}", none.out);
    assert_eq!(bytes(&w), was);
}

/// No parity scenario: the scenario harness types no end of input.
#[test]
fn an_interactive_session_cut_short_by_the_end_of_input_leaves_the_patch_list_unchanged() {
    let (mut w, _) = with_prs(3);
    let was = bytes(&w);
    for answers in [&[EOF][..], &["3", "1", EOF], &["3", "1", "y", "2", EOF]] {
        let r = run_with(&mut w, With::answers(answers), &["move"]);
        assert_eq!(r.code, 1, "{answers:?}: {}", r.out);
        assert!(r.out.contains("the patch list is unchanged"), "{answers:?}: {}", r.out);
        assert_eq!(bytes(&w), was);
    }
}

/// The files and directories below `dir`, relative and sorted; empty when it is missing.
fn tree_listing(dir: &Path) -> String {
    fn walk(dir: &Path, base: &Path, out: &mut Vec<String>) {
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            out.push(path.strip_prefix(base).unwrap().display().to_string());
            if path.is_dir() {
                walk(&path, base, out);
            }
        }
    }
    let mut out = Vec::new();
    walk(dir, dir, &mut out);
    out.sort();
    out.join("\n")
}

/// What a proposal must leave as it was (SC-005): every ref, the checkout
/// and the recorded resolutions.
fn untouched(w: &World) -> [String; 5] {
    [
        git(w, &w.clone, &["for-each-ref"]),
        git(w, &w.clone, &["status", "--porcelain"]),
        git(w, &w.clone, &["rev-parse", "HEAD"]),
        tree_listing(&w.clone.join(".git/rr-cache")),
        refs(w),
    ]
}

/// `parity:patches-move-propose-fetch` compares the refusal, the fetch and
/// `--yes` off a terminal; here the question is answered on one.
#[test]
fn propose_moves_an_own_branch_after_a_pr_it_clashes_with_either_way_and_leaves_everything_else_as_it_was() {
    let mut w = world();
    no_gh(&mut w);
    branch(&mut w, "mine", &[("base.txt", &conflicting_line("MINE"))]);
    pull_request(&mut w, UPSTREAM_REPO, 120, &[("base.txt", &conflicting_line("PR"))]);
    pull_request(&mut w, UPSTREAM_REPO, 121, &[("other.txt", "other\n")]);
    let h = stub_harness(&w, "exit 1");
    configure(
        &w,
        &["#121", "mine", "#120"],
        Extra::list(json!({ "harness": h.config(json!({})) })),
    );
    // Nothing fetched yet: refused, naming the patches, with the hint.
    let unfetched = run(&mut w, &["move", "--propose"]);
    assert_eq!(unfetched.code, 1, "{}", unfetched.all());
    assert!(
        unfetched
            .err
            .contains("no fetched commit for acme/widget#121, acme/widget#120"),
        "{}",
        unfetched.err
    );
    assert!(
        unfetched.err.contains("debaser move --propose --fetch"),
        "{}",
        unfetched.err
    );
    // --fetch fetches first; off a terminal the proposal is printed, not applied.
    let was = bytes(&w);
    let fetched = run(&mut w, &["move", "--propose", "--fetch"]);
    assert_eq!(fetched.code, 0, "{}", fetched.all());
    assert!(fetched.err.contains("fetching acme/widget#120"), "{}", fetched.err);
    assert!(
        fetched.out.contains("run debaser move --propose --yes to apply it"),
        "{}",
        fetched.out
    );
    assert_eq!(bytes(&w), was);
    // From the last fetch on: nothing but unreachable objects is written (SC-005).
    let before = untouched(&w);
    let shown = run(&mut w, &["move", "--propose"]);
    assert_eq!(shown.code, 0, "{}", shown.all());
    assert_eq!(untouched(&w), before);
    let out = &shown.out;
    assert!(
        out.contains("#2 mine after #3 acme/widget#120: both change base.txt; mine is your branch"),
        "{out}"
    );
    assert!(
        out.contains("conflicts no order avoids (the next build hands them to the harness):"),
        "{out}"
    );
    assert!(out.contains("mine and acme/widget#120: base.txt"), "{out}");
    assert!(matches(out, r"^ +1 acme/widget#121 +1 acme/widget#121$"), "{out}");
    assert!(matches(out, r"^ +2 mine +2 acme/widget#120$"), "{out}");
    assert!(out.contains("conflicts: current order 1, proposed order 1"), "{out}");
    // A no on the terminal changes nothing; a yes applies, never building or calling the harness.
    let declined = run_with(&mut w, With::answers(&["n"]), &["move", "--propose"]);
    assert_eq!(declined.code, 0, "{}", declined.out);
    assert!(
        plain(&declined.out).ends_with("the order is unchanged\n"),
        "{}",
        declined.out
    );
    assert_eq!(bytes(&w), was);
    let lock = dir_of(&w).join("lock");
    let (applied, holders) = watching_lock(lock, || run_with(&mut w, With::answers(&["y"]), &["move", "--propose"]));
    assert_eq!(applied.code, 0, "{}", applied.out);
    // The run lock is held across "Apply this order?" (FR-023).
    assert_eq!(holders, BTreeSet::from(["move".to_string()]));
    assert_eq!(count(&applied.out, "Apply this order? [y/N] "), 1, "{}", applied.out);
    assert_eq!(order(&w), ["acme/widget#121", "acme/widget#120", "mine"]);
    assert_eq!(h.calls(), 0);
    let after = untouched(&w);
    assert_eq!(after[..3], before[..3]);
    assert_eq!(after[4], before[4]);
}

/// `parity:patches-move-propose-kept` runs the same pair off a terminal.
#[test]
fn propose_keeps_two_prs_that_clash_either_way_in_order_and_says_the_order_is_already_the_best() {
    let mut w = world();
    no_gh(&mut w);
    pull_request(&mut w, UPSTREAM_REPO, 130, &[("base.txt", &conflicting_line("ONE"))]);
    pull_request(&mut w, UPSTREAM_REPO, 131, &[("base.txt", &conflicting_line("TWO"))]);
    configure(&w, &["#130", "#131"], Extra::default());
    let was = bytes(&w);
    let r = run_with(&mut w, With::answers(&["y"]), &["move", "--propose", "--fetch"]);
    assert_eq!(r.code, 0, "{}", r.out);
    let out = plain(&r.out);
    assert!(out.contains("acme/widget#130 and acme/widget#131: base.txt"), "{out}");
    assert!(
        out.ends_with("the current order is already the best order found\n"),
        "{out}"
    );
    assert!(!out.contains("Apply this order?"), "{out}");
    assert_eq!(bytes(&w), was);
}

#[test]
fn propose_tests_a_pinned_patch_at_its_pin_and_with_no_patch_taking_part_the_order_is_already_the_best() {
    let mut w = world();
    no_gh(&mut w);
    let pin = branch(&mut w, "pinned", &[("base.txt", &conflicting_line("PIN"))]);
    git(&w, &w.clone, &["checkout", "-q", "pinned"]);
    commit(
        &w,
        &w.clone,
        &[("base.txt", "one\ntwo\nthree\n"), ("later.txt", "later\n")],
        "pinned: undo",
    );
    git(&w, &w.clone, &["checkout", "-q", "main"]);
    pull_request(&mut w, UPSTREAM_REPO, 140, &[("base.txt", &conflicting_line("PR"))]);
    configure(
        &w,
        &["pinned", "#140"],
        Extra::default().patch("pinned", json!({ "pin": pin })),
    );
    let r = run(&mut w, &["move", "--propose", "--fetch"]);
    assert_eq!(r.code, 0, "{}", r.all());
    // At its tip the branch would merge cleanly; at its pin it clashes with the PR.
    assert!(r.out.contains("pinned and acme/widget#140: base.txt"), "{}", r.out);
    // Contained in upstream: skipped, so no patch takes part and no pair is tested.
    let mut v = world();
    git(&v, &v.clone, &["branch", "old-one", "upstream/main"]);
    git(&v, &v.clone, &["branch", "old-two", "upstream/main"]);
    configure(&v, &["old-one", "old-two"], Extra::default());
    let none = run(&mut v, &["move", "--propose"]);
    assert_eq!(none.code, 0, "{}", none.all());
    assert!(
        none.out
            .contains("skipped (in upstream already; they keep their place):"),
        "{}",
        none.out
    );
    assert!(
        none.out
            .ends_with("the current order is already the best order found\n"),
        "{}",
        none.out
    );
}

#[test]
fn propose_reads_an_own_branch_that_exists_only_on_origin() {
    let mut w = world();
    own_pull_request(&mut w, 150, "pushed-only", &[("base.txt", &conflicting_line("PUSHED"))]);
    branch(&mut w, "local", &[("base.txt", &conflicting_line("LOCAL"))]);
    configure(&w, &["pushed-only", "local"], Extra::default());
    let r = run(&mut w, &["move", "--propose"]);
    assert_eq!(r.code, 0, "{}", r.all());
    assert!(r.out.contains("pushed-only and local: base.txt"), "{}", r.out);
}

/// The report is written in the v2 envelope (`result.json` of this debaser).
#[test]
fn propose_skips_a_patch_the_last_build_found_merged_upstream_unless_it_is_pinned() {
    let mut w = world();
    no_gh(&mut w);
    pull_request(&mut w, UPSTREAM_REPO, 160, &[("pr160.txt", "160\n")]);
    pull_request(&mut w, UPSTREAM_REPO, 161, &[("pr161.txt", "161\n")]);
    configure(&w, &["#160", "#161"], Extra::default());
    assert_eq!(run(&mut w, &["move", "--propose", "--fetch"]).code, 0);
    // A squash merge leaves the PR's commit outside upstream: only the report says it is merged.
    let pr = Source::Pr {
        repo: UPSTREAM_REPO.into(),
        number: 160,
    };
    let stamp = dir_of(&w).join("reports/20261101-100000");
    fs::create_dir_all(&stamp).unwrap();
    let result = json!({
        "command": "build",
        "outcome": "success",
        "patches": [{ "source": pr, "display": "acme/widget#160", "state": "skipped-merged" }, null, { "state": "merged" }],
    });
    fs::write(
        stamp.join("result.json"),
        json!({ "version": 2, "result": result }).to_string(),
    )
    .unwrap();
    let skipped = run(&mut w, &["move", "--propose"]);
    assert_eq!(skipped.code, 0, "{}", skipped.all());
    assert!(
        matches(
            &skipped.out,
            r"skipped \(in upstream already; they keep their place\):\n +acme/widget#160$"
        ),
        "{}",
        skipped.out
    );
    // A pinned patch merges its own commit: an old merged state doesn't skip it.
    let mut list = load(&w);
    list.patches[0].pin = Some(git(&w, &w.clone, &["rev-parse", &private_ref(&pr).unwrap()]));
    patchlist::save(&dir_of(&w), &list).unwrap();
    let pinned = run(&mut w, &["move", "--propose"]);
    assert_eq!(pinned.code, 0, "{}", pinned.all());
    assert!(!pinned.out.contains("skipped (in upstream already"), "{}", pinned.out);
}

/// Port of `tests/integration/order-perf.test.ts` (SC-004), which ran only
/// with `DEBASER_PERF=1`.
#[test]
#[ignore = "SC-004 performance check on 10,000 tracked files; run with --ignored"]
fn move_propose_for_15_patches_on_10_000_tracked_files_takes_under_30_seconds() {
    let mut w = world();
    no_gh(&mut w);
    for d in 0..100 {
        let dir = w.seed.join(format!("src/d{d}"));
        fs::create_dir_all(&dir).unwrap();
        for f in 0..100 {
            fs::write(
                dir.join(format!("f{f}.txt")),
                format!("file {d}/{f}\none\ntwo\nthree\n"),
            )
            .unwrap();
        }
    }
    git(&w, &w.seed, &["add", "-A"]);
    git(&w, &w.seed, &["commit", "-q", "-m", "ten thousand files"]);
    git(&w, &w.seed, &["push", "-q", "origin", "main"]);
    git(&w, &w.clone, &["fetch", "-q", "upstream"]);
    // Every third patch shares a file with the one before it.
    let numbers: Vec<u32> = (201..216).collect();
    for (i, n) in numbers.iter().enumerate() {
        let file = format!("src/d{}/f0.txt", if i % 3 == 2 { i - 1 } else { i });
        let text = format!("file\none\nPR {n}\nthree\n");
        pull_request(&mut w, UPSTREAM_REPO, *n, &[(&file, &text)]);
    }
    let args: Vec<String> = numbers.iter().map(|n| format!("#{n}")).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    configure(&w, &args, Extra::default());
    assert_eq!(run(&mut w, &["move", "--propose", "--fetch"]).code, 0);
    let started = Instant::now();
    let r = run(&mut w, &["move", "--propose"]);
    let took = started.elapsed();
    eprintln!("move --propose: {} ms for 15 patches on 10,000 files", took.as_millis());
    assert_eq!(r.code, 0, "{}", r.all());
    assert!(took < Duration::from_secs(30), "{took:?}");
}
