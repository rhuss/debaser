//! The fetch phase is bounded by the slowest fetch, not their sum (SC-004,
//! User Story 3 scenario 1, T093).
//!
//! Eight patches on eight remotes, each fetch held one second by the test
//! world's `git` wrapper (`remote_delay`); 0.1.2 fetched them one after
//! another in about eight seconds. The fetch phase is timed on the real
//! clock (no test hooks, so the default eight fetches at a time) from the
//! moment `debaser: fetching upstream main` arrives on standard error to the
//! first line after the fetches, `debaser: resetting …`, and must take
//! less than three seconds.

#[path = "support/mod.rs"]
mod support;

use std::io::{BufRead, BufReader};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use support::world::{Action, Change, Format, Invocation, RemoteDelay, Status, World};

const PATCHES: usize = 8;
const DELAY_MS: u64 = 1000;
const LIMIT: Duration = Duration::from_secs(3);

fn ok(w: &World, args: &[&str]) {
    let mut inv = Invocation::new(args);
    inv.hooks = false;
    let out = w
        .run(std::path::Path::new(env!("CARGO_BIN_EXE_debaser")), &inv)
        .unwrap_or_else(|e| panic!("debaser {}: {e}", args.join(" ")));
    assert_eq!(
        out.status,
        Status::Code(0),
        "debaser {}:\n{}",
        args.join(" "),
        String::from_utf8_lossy(&out.stderr)
    );
}

/// The lines of standard error of `debaser <args>` in the clone, each with
/// the time it arrived since the start, and the exit code.
fn timed(w: &World, args: &[&str]) -> (Vec<(Duration, String)>, Option<i32>) {
    let mut inv = Invocation::new(args);
    inv.hooks = false;
    let started = Instant::now();
    let mut child = Command::new(env!("CARGO_BIN_EXE_debaser"))
        .args(args)
        .current_dir(w.cwd_of(&inv))
        .env_clear()
        .envs(w.run_env(&inv))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .expect("debaser starts");
    let mut lines = Vec::new();
    for line in BufReader::new(child.stderr.take().expect("stderr")).lines() {
        lines.push((started.elapsed(), line.expect("a line of stderr")));
    }
    (lines, child.wait().expect("debaser ends").code())
}

#[test]
fn eight_fetches_held_one_second_each_take_less_than_three_seconds() {
    let mut w = World::new(Format::V2).unwrap_or_else(|e| panic!("the test world: {e}"));
    w.use_stub_steps().unwrap();
    for n in 1..=PATCHES {
        let repo = format!("fork{n}/widget");
        w.fork_branch(
            &repo,
            "topic",
            &Change {
                file: Some(format!("topic{n}.txt")),
                ..Default::default()
            },
        )
        .unwrap();
        ok(
            &w,
            &["add", &format!("{repo}:topic"), "--description", &format!("topic {n}")],
        );
    }
    for n in 1..=PATCHES {
        w.apply(&Action::RemoteDelay(RemoteDelay {
            remote: format!("fork{n}/widget"),
            ms: DELAY_MS,
        }))
        .unwrap();
    }
    let (lines, code) = timed(&w, &["build", "--rebase", "off"]);
    let log: String = lines
        .iter()
        .map(|(at, l)| format!("{:>7.3}s {l}\n", at.as_secs_f64()))
        .collect();
    assert_eq!(code, Some(0), "the build failed:\n{log}");
    let at = |prefix: &str| {
        lines
            .iter()
            .find(|(_, l)| l.starts_with(prefix))
            .map(|(t, _)| *t)
            .unwrap_or_else(|| panic!("no line starting with {prefix:?}:\n{log}"))
    };
    let (start, end) = (at("debaser: fetching upstream main"), at("debaser: resetting "));
    let took = end - start;
    eprintln!("the fetch phase took {took:?}:\n{log}");
    for n in 1..=PATCHES {
        assert!(
            log.contains(&format!("debaser: fetching fork{n}/widget:topic\n")),
            "fork{n} was not fetched:\n{log}"
        );
    }
    assert!(
        took < LIMIT,
        "the fetch phase took {took:?} (at most {LIMIT:?}):\n{log}"
    );
    // The delay held the fetches: a fetch phase faster than one of them means
    // the wrapper did not delay, and the bound above proved nothing.
    assert!(
        took >= std::time::Duration::from_millis(DELAY_MS),
        "the fetch phase took {took:?}, less than one delayed fetch:\n{log}"
    );
}
