//! T080: the live view keeps moving while the run waits (User Story 2,
//! scenario 2, FR-006). A build on a pseudo-terminal of 100x40, with none of
//! the test hooks, blocks for 2 s, once in a recipe step and once in a git
//! call of the run itself (a `post-merge` hook under `git merge`). While it
//! blocks, the spinner in the frames must change at least every 200 ms.
//!
//! The blocking command writes a marker file when it starts and one when it
//! ends; the test notes when each appears while it reads the terminal, so
//! the window does not depend on the frame's layout. `terminal/mod.rs`
//! explains `DEBASER_LIVE_SUBJECT`, which runs these against another binary.

#[path = "support/mod.rs"]
mod support;
#[path = "terminal/mod.rs"]
mod terminal;

use std::collections::BTreeMap;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use support::world::{Action, StepChange, StubSteps, World};
use terminal::{Session, Subject, change, quoted, subject};

/// The longest the spinner may stand still while the run blocks.
const BOUND: Duration = Duration::from_millis(200);

/// One build at a time, so neither test measures the other's load.
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

/// Whether `DEBASER_SKIP_CADENCE` asks to skip these tests. CI sets it on the
/// GitHub macOS runner, whose virtual machine stalls the drawing thread for
/// about 120 ms at times, so a frame comes 2 ticks late; the tests still run
/// locally and on the Linux runner.
fn skipped() -> bool {
    let skip = std::env::var_os("DEBASER_SKIP_CADENCE").is_some_and(|v| !v.is_empty());
    if skip {
        eprintln!("skipped: DEBASER_SKIP_CADENCE is set");
    }
    skip
}

/// What blocks: writes `<marks>/started`, waits 2 s, writes `<marks>/ended`,
/// once per world.
fn blocking(marks: &Path) -> String {
    let m = quoted(marks);
    format!("[ -e {m}/started ] && exit 0; touch {m}/started; sleep 2; touch {m}/ended")
}

/// A world with the own branch `mine` added, the stub recipe, and a
/// directory for the marker files.
fn world(s: &Subject) -> (World, std::path::PathBuf) {
    let mut w = s.world();
    w.own_branch("mine", "upstream/main", &change("mine.txt", "mine\n"))
        .unwrap();
    w.use_stub_steps().unwrap();
    let marks = w.root.join("marks");
    std::fs::create_dir_all(&marks).unwrap();
    s.ok(&w, &["add", "mine", "Mine"]);
    (w, marks)
}

/// Runs `build` on a terminal and checks the spinner while the blocking
/// command runs: from the moment its start marker appears to the moment its
/// end marker does, no gap between two spinner changes (or between an edge
/// of that window and the nearest change) may exceed [`BOUND`].
fn spinner_keeps_moving(w: &World, s: &Subject, marks: &Path) {
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let mut run = Session::start(w, s, &["build"], &[], 100, 40);
    let (mut started, mut ended) = (None, None);
    let limit = Instant::now() + Duration::from_secs(240);
    while ended.is_none() && !run.exited() && Instant::now() < limit {
        run.pump(Duration::from_millis(2));
        if started.is_none() && marks.join("started").exists() {
            started = Some(Instant::now());
        }
        if started.is_some() && marks.join("ended").exists() {
            ended = Some(Instant::now());
        }
    }
    let (code, _) = run.finish(Duration::from_secs(240));
    assert_eq!(code, 0, "the build failed:\n{}", run.tail());
    let (Some(started), Some(ended)) = (started, ended) else {
        panic!("the blocking command never ran:\n{}", run.tail());
    };
    // A change: a frame whose spinners differ from the frame before.
    let frames = run.frames();
    let mut changes = Vec::new();
    let mut before = String::new();
    for f in &frames {
        let spinners = f.spinners();
        if !spinners.is_empty() && spinners != before {
            changes.push(f.at);
        }
        before = spinners;
    }
    let mut points = vec![started];
    points.extend(changes.iter().copied().filter(|t| *t > started && *t < ended));
    points.push(ended);
    let worst = points.windows(2).map(|p| p[1] - p[0]).max().unwrap();
    eprintln!(
        "{} spinner changes in {} ms of blocking, longest gap {} ms",
        points.len() - 2,
        (ended - started).as_millis(),
        worst.as_millis()
    );
    if worst > BOUND {
        // Milliseconds after the start marker (negative before it).
        let ms = |t: Instant| {
            if t >= started {
                (t - started).as_millis() as i64
            } else {
                -((started - t).as_millis() as i64)
            }
        };
        let listed: Vec<String> = frames
            .iter()
            .filter(|f| f.at + Duration::from_secs(1) >= started && f.at <= ended + Duration::from_secs(1))
            .map(|f| format!("{:>6} ms  {}", ms(f.at), f.spinners()))
            .collect();
        panic!(
            "the spinner stood still for {} ms while the run blocked ({} ms from start to end marker, {} frames in all); frames around the window:\n{}",
            worst.as_millis(),
            (ended - started).as_millis(),
            frames.len(),
            listed.join("\n")
        );
    }
}

#[test]
fn the_spinner_changes_at_least_every_200_ms_while_a_step_blocks() {
    if skipped() {
        return;
    }
    let s = subject();
    let (mut w, marks) = world(&s);
    w.apply(&Action::StubSteps(StubSteps {
        steps: BTreeMap::from([(
            "test".to_string(),
            StepChange {
                run: Some(vec!["sh".into(), "-c".into(), blocking(&marks)]),
                ..Default::default()
            },
        )]),
        ..Default::default()
    }))
    .unwrap();
    spinner_keeps_moving(&w, &s, &marks);
}

#[test]
fn the_spinner_changes_at_least_every_200_ms_while_a_git_call_blocks() {
    // `git merge` runs the hook before it returns, so the run's own thread
    // waits in git (0.1.x's synchronous `Bun.spawnSync`), not in a step.
    if skipped() {
        return;
    }
    let s = subject();
    let (w, marks) = world(&s);
    let hook = w.clone.join(".git/hooks/post-merge");
    std::fs::create_dir_all(hook.parent().unwrap()).unwrap();
    std::fs::write(&hook, format!("#!/bin/sh\n{}\n", blocking(&marks))).unwrap();
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
    spinner_keeps_moving(&w, &s, &marks);
}
