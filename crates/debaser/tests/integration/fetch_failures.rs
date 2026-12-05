//! Failing fetches in the fetch pool (FR-015, User Story 3 scenario 3,
//! T095): the failure reported is the first in patch-list order, with 0.1.2's
//! wording; the fetches still running are cancelled once it is known; nothing
//! of a later patch shows; and the plain output is that of one fetch at a time
//! (`DEBASER_TEST_FETCH_JOBS=1`, the parity runs' setting, which fetches as
//! 0.1.2 did).

use std::time::{Duration, Instant};

use crate::common::*;
use crate::support::world::{Action, RemoteDelay};

/// A plain run with `n` fetches at a time.
fn jobs(n: usize) -> With {
    With {
        env: vec![("DEBASER_TEST_FETCH_JOBS".into(), n.to_string())],
        ..Default::default()
    }
}

/// Every fetch from a URL containing `remote` waits `ms` first.
fn delay(w: &mut World, remote: &str, ms: u64) {
    w.apply(&Action::RemoteDelay(RemoteDelay {
        remote: remote.into(),
        ms,
    }))
    .unwrap();
}

const NOTHING_RESET: &str = "  nothing was reset; fix the source or remove the patch, then build\n";

#[test]
fn of_two_failing_patches_the_first_in_list_order_is_reported_as_with_one_fetch_at_a_time() {
    let mut w = world();
    pull_request(&mut w, "acme/widget", 1, &[("one.txt", "one\n")]);
    pull_request(&mut w, "acme/widget", 3, &[("three.txt", "three\n")]);
    fork_branch(&mut w, "other/widget", "topic", &[("topic.txt", "topic\n")]);
    // Upstream has no PR 2 and the fork no branch `gone`; the PRs share one
    // fetch from upstream, the fork branches one from the fork.
    let patches = ["#1", "#2", "#3", "other/widget:topic", "other/widget:gone"];
    configure(&w, &patches, Extra::default());
    let before = head(&w);
    let one = run_with(&mut w, jobs(1), &["build"]);
    let eight = run_with(&mut w, jobs(8), &["build"]);
    assert_eq!((one.code, eight.code), (1, 1), "{}\n{}", one.all(), eight.all());
    assert_eq!(eight.out, one.out);
    assert_eq!(eight.err, one.err);
    let fetched = |at: &str| format!("debaser: fetching {at}\n");
    for shown in ["upstream main", "acme/widget#1", "acme/widget#2"] {
        assert!(eight.err.contains(&fetched(shown)), "{shown}:\n{}", eight.err);
    }
    for later in ["acme/widget#3", "other/widget:topic", "other/widget:gone"] {
        assert!(!eight.err.contains(&fetched(later)), "{later}:\n{}", eight.err);
    }
    let failure = eight
        .err
        .split_once(&fetched("acme/widget#2"))
        .map(|(_, rest)| rest)
        .unwrap_or_default();
    assert!(
        failure.starts_with("debaser: cannot fetch acme/widget#2: ") && failure.ends_with(NOTHING_RESET),
        "{}",
        eight.err
    );
    assert!(!eight.err.contains("other/widget:gone"), "{}", eight.err);
    // Nothing was reset or merged, and no run was saved.
    assert_eq!(head(&w), before);
    assert!(state(&w).is_none());
}

#[test]
fn a_later_patch_failing_first_waits_for_the_earlier_ones_and_cancels_the_rest() {
    let mut w = world();
    let slow = fork_branch(&mut w, "slow/widget", "topic", &[("slow.txt", "slow\n")]);
    fork_branch(&mut w, "late/widget", "topic", &[("late.txt", "late\n")]);
    fork_branch(&mut w, "other/widget", "topic", &[("topic.txt", "topic\n")]);
    let patches = ["slow/widget:topic", "other/widget:gone", "late/widget:topic"];
    configure(&w, &patches, Extra::default());
    delay(&mut w, "slow/widget", 3_000);
    delay(&mut w, "late/widget", 60_000);
    let started = Instant::now();
    let eight = run_with(&mut w, jobs(8), &["build"]);
    let took = started.elapsed();
    assert_eq!(eight.code, 1, "{}", eight.all());
    // `other/widget:gone` failed at once; debaser still waited for the slow
    // fetch before it (its ref is there), then cancelled the late one, which
    // would have taken a minute (its ref is not).
    assert_eq!(
        tip(&w, "refs/debaser/slow/widget/heads/topic").as_deref(),
        Some(slow.as_str())
    );
    assert_eq!(tip(&w, "refs/debaser/late/widget/heads/topic"), None);
    assert!(
        took >= Duration::from_secs(3) && took < Duration::from_secs(30),
        "took {took:?}"
    );
    assert!(
        eight.err.ends_with(&format!(
            "debaser: fetching slow/widget:topic\ndebaser: fetching other/widget:gone\ndebaser: cannot fetch other/widget:gone: fatal: couldn't find remote ref refs/heads/gone\n{NOTHING_RESET}"
        )),
        "{}",
        eight.err
    );
    assert!(!eight.err.contains("late/widget"), "{}", eight.err);
    let one = run_with(&mut w, jobs(1), &["build"]);
    assert_eq!((one.code, &one.out, &one.err), (1, &eight.out, &eight.err));
}

/// Notes and warnings of the fetch phase: a closed PR, a PR merged elsewhere
/// than the fetched upstream, and a PR gh can't tell about.
fn noted(w: &mut World) {
    pull_request(w, "acme/widget", 1, &[("one.txt", "one\n")]);
    pull_request(w, "acme/widget", 2, &[("two.txt", "two\n")]);
    pull_request(w, "acme/widget", 3, &[("three.txt", "three\n")]);
    stub_gh(
        w,
        vec![
            ("acme/widget#1", gh("CLOSED", "one")),
            ("acme/widget#2", gh("MERGED", "two")),
        ],
    );
}

#[test]
fn notes_and_warnings_come_in_list_order_as_with_one_fetch_at_a_time() {
    let mut w = world();
    noted(&mut w);
    fork_branch(&mut w, "slow/widget", "topic", &[("slow.txt", "slow\n")]);
    // The slow fork's fetch ends last; the PRs, fetched together and asked
    // of gh at once, end first, yet everything shows in list order.
    configure(&w, &["slow/widget:topic", "#1", "#2", "#3"], Extra::default());
    delay(&mut w, "slow/widget", 1_500);
    let one = run_with(&mut w, jobs(1), &["build"]);
    let eight = run_with(&mut w, jobs(8), &["build"]);
    assert_eq!((one.code, eight.code), (0, 0), "{}\n{}", one.all(), eight.all());
    assert_eq!(eight.err, one.err);
    // The report's id comes from the test clock, which the pool's fetch items move on.
    let summary = |out: &str| {
        out.lines()
            .filter(|l| !l.starts_with("  report: "))
            .collect::<Vec<_>>()
            .join("\n")
    };
    assert_eq!(summary(&eight.out), summary(&one.out));
    let at = |text: &str| {
        eight
            .out
            .find(text)
            .unwrap_or_else(|| panic!("no {text:?} in\n{}", eight.out))
    };
    let order = [
        at("merged slow/widget:topic"),
        at("merged acme/widget#3"),
        at("warning: acme/widget#1 the PR was closed without merging"),
        at("warning: acme/widget#3: gh could not tell the PR's state"),
        at("note: acme/widget#2: the PR is merged, but not into the fetched main"),
    ];
    assert!(order.windows(2).all(|p| p[0] < p[1]), "{}", eight.out);
}

#[test]
fn nothing_of_a_patch_after_the_failure_shows_though_it_was_fetched() {
    let mut w = world();
    noted(&mut w);
    fork_branch(&mut w, "other/widget", "topic", &[("topic.txt", "topic\n")]);
    // #1's warning comes before the failure; #3's after it, though #3 is
    // fetched (with #1) and asked of gh before the failure is known.
    configure(&w, &["#1", "other/widget:gone", "#3"], Extra::default());
    let one = run_with(&mut w, jobs(1), &["build"]);
    let eight = run_with(&mut w, jobs(8), &["build"]);
    assert_eq!((one.code, eight.code), (1, 1), "{}\n{}", one.all(), eight.all());
    assert_eq!((&eight.out, &eight.err), (&one.out, &one.err));
    assert!(eight.err.contains("cannot fetch other/widget:gone"), "{}", eight.err);
    assert!(!eight.all().contains("acme/widget#3"), "{}", eight.all());
    assert!(state(&w).is_none());
}
