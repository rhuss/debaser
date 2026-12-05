//! Signals end debaser with 130, 143 or 129 after the interruption cleanups
//! ran, newest first (R7).
//!
//! The first tests use the binary's signal fixture
//! (`DEBASER_TEST_FIXTURE=signals`), always of the crate's own binary. The
//! rest (T081) interrupt real runs in the test world on a pseudo-terminal,
//! where a job-control shell starts debaser as a user's shell does (see
//! `terminal/mod.rs`, which also explains `DEBASER_LIVE_SUBJECT`): a build
//! while a step runs, a build while one fetch hangs, and a build that asks
//! whether to trust the repository recipe. Each runs with the live view and
//! plainly (`NO_COLOR=1`).
//!
//! How the signal arrives: Ctrl-C is typed on the terminal (SIGINT to
//! debaser's process group, not to a step, which runs in its own group),
//! SIGTERM goes to debaser alone (`kill <pid>`), SIGHUP to its process group
//! (as when the terminal goes away). The hanging fetch gets SIGTERM on the
//! process group, which its git shares: 0.1.x runs git synchronously and
//! handles a signal sent to debaser alone only after the fetch returns.

#[path = "support/mod.rs"]
mod support;
#[path = "terminal/mod.rs"]
mod terminal;

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use support::world::{Action, Format, RemoteDelay, StepChange, StubSteps, Variants, World};
use terminal::{Proc, RESTORE, Session, change, descendants, left_after, quoted, subject};

fn scratch(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("debaser-signals-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn fixture(mode: &str, log: &PathBuf) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_debaser"));
    c.env("DEBASER_TEST_FIXTURE", "signals")
        .env("DEBASER_TEST_FIXTURE_MODE", mode)
        .env("DEBASER_TEST_FIXTURE_LOG", log)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    c
}

/// Starts the waiting fixture, sends `signal` once it is ready, and returns
/// the exit code and the cleanup log.
fn interrupted_by(signal: i32, tag: &str) -> (Option<i32>, String) {
    interrupted_in("wait", signal, tag)
}

/// The same with the fixture in `mode`.
fn interrupted_in(mode: &str, signal: i32, tag: &str) -> (Option<i32>, String) {
    let dir = scratch(tag);
    let log = dir.join("log");
    let mut child = fixture(mode, &log).spawn().unwrap();
    let mut ready = String::new();
    BufReader::new(child.stdout.take().unwrap())
        .read_line(&mut ready)
        .unwrap();
    assert_eq!(ready, "ready\n");
    // SAFETY: plain syscall on our own child's pid.
    unsafe { libc::kill(child.id() as i32, signal) };
    let started = Instant::now();
    let status = loop {
        if let Some(s) = child.try_wait().unwrap() {
            break s;
        }
        if started.elapsed() >= Duration::from_secs(5) {
            let _ = child.kill();
            let _ = child.wait();
            let _ = std::fs::remove_dir_all(&dir);
            panic!("the fixture ignored the signal");
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    let text = std::fs::read_to_string(&log).unwrap_or_default();
    let _ = std::fs::remove_dir_all(&dir);
    (status.code(), text)
}

#[test]
fn sigint_ends_with_130_after_the_cleanups_ran_newest_first() {
    assert_eq!(
        interrupted_by(libc::SIGINT, "int"),
        (Some(130), "second\nfirst\n".to_string())
    );
}

#[test]
fn sigterm_ends_with_143() {
    assert_eq!(
        interrupted_by(libc::SIGTERM, "term"),
        (Some(143), "second\nfirst\n".to_string())
    );
}

#[test]
fn sighup_ends_with_129() {
    assert_eq!(
        interrupted_by(libc::SIGHUP, "hup"),
        (Some(129), "second\nfirst\n".to_string())
    );
}

#[test]
fn a_child_the_cleanups_killed_is_not_acted_on_while_they_run() {
    // Without the halt, the waiting thread appends `acted` (and could start
    // more children) while the slow cleanup still runs.
    assert_eq!(
        interrupted_in("group", libc::SIGINT, "group"),
        (Some(130), "second\nfirst\n".to_string())
    );
}

#[test]
fn a_cleanup_interrupted_itself_ends_with_every_cleanup_run_again() {
    // A second Ctrl-C during a cleanup's git: as 0.1.2, the nested interruption
    // runs every cleanup again, the interrupted one too, and its code wins.
    assert_eq!(
        interrupted_in("nested", libc::SIGTERM, "nested"),
        (Some(130), "nested\nagain\nsecond\nfirst\n".to_string())
    );
}

#[test]
fn a_child_ended_by_sigint_stops_debaser_with_130() {
    let dir = scratch("child");
    let log = dir.join("log");
    let out = fixture("child", &log).output().unwrap();
    assert_eq!(out.status.code(), Some(130));
    assert_eq!(std::fs::read_to_string(&log).unwrap(), "second\nfirst\n");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_panic_restores_the_terminal() {
    let dir = scratch("panic");
    let log = dir.join("log");
    let out = fixture("panic", &log).output().unwrap();
    assert!(!out.status.success());
    assert_eq!(std::fs::read_to_string(&log).unwrap(), "restored\n");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Where panics unwind (the test binary), a panic that `contained` catches
/// leaves the terminal to its owner: the run goes on, and its view still ends
/// with its card or the plain fallback.
#[test]
fn a_contained_panic_leaves_the_terminal_restore_alone() {
    let dir = scratch("contained");
    let log = dir.join("log");
    let out = fixture("contained", &log).output().unwrap();
    assert!(out.status.success(), "{out:?}");
    assert_eq!(std::fs::read_to_string(&log).unwrap(), "caught\n");
    let _ = std::fs::remove_dir_all(&dir);
}

/// How a signal reaches debaser.
#[derive(Clone, Copy, Debug)]
enum Send {
    /// Ctrl-C typed on the terminal: SIGINT to the foreground process group.
    CtrlC,
    /// `kill -<signal> <pid>`.
    Alone(i32),
    /// `kill -<signal> -- -<pgid>`.
    Group(i32),
}

impl Send {
    fn to(self, run: &mut Session) {
        match self {
            Send::CtrlC => run.type_bytes(b"\x03"),
            Send::Alone(signal) => run.signal(signal),
            Send::Group(signal) => run.signal_group(signal),
        }
    }
}

/// `NO_COLOR=1` turns the live view off, so debaser prints plain lines on
/// the terminal.
fn view_env(live: bool) -> Vec<(&'static str, &'static str)> {
    if live { Vec::new() } else { vec![("NO_COLOR", "1")] }
}

/// What an interrupted run left.
struct Interrupted {
    code: i32,
    /// What the terminal showed, without the shell's exit line.
    out: Vec<u8>,
    /// The end of `out`, made visible.
    tail: String,
    /// Whether the lock was held when the signal went out, and is still there.
    locked_before: bool,
    locked_after: bool,
    /// The processes below debaser when the signal went out, and debaser.
    before: Vec<Proc>,
    /// Those of them, and of their process groups, still alive 5 s after the exit.
    left: (Vec<Proc>, Vec<i32>),
    /// From the signal to the exit.
    took: Duration,
}

impl Interrupted {
    /// The checks every interrupted run passes: the exit code, the lock
    /// released, every process debaser had started gone with its process
    /// group (and nothing left in debaser's own group), and the terminal as
    /// it was: after the live view the output ends with its restore
    /// sequence, and plain output never changed the terminal (no escape
    /// sequence at all).
    fn check(&self, code: i32, live: bool) {
        self.ended(code);
        if live {
            assert!(
                self.out.ends_with(RESTORE),
                "the terminal is not restored at the end; it showed at the end:\n{}",
                self.tail
            );
        } else {
            assert!(
                !self.out.contains(&0x1b),
                "the plain run wrote escape sequences:\n{}",
                self.tail
            );
        }
    }

    /// `check` for a pinned view (`--verbose` on 20 rows or more) on a
    /// terminal of `rows` rows: it had set a scroll region, and its restore
    /// resets it and moves the cursor below the log (`ESC[<rows>;1H` and a
    /// line break the terminal turns into CR LF), where the prompt goes.
    fn check_pinned(&self, code: i32, rows: u16) {
        self.ended(code);
        let region = format!(";{rows}r");
        assert!(
            self.out.windows(region.len()).any(|w| w == region.as_bytes()),
            "the pinned view set no scroll region:\n{}",
            self.tail
        );
        let below = [RESTORE, format!("\x1b[{rows};1H\r\n").as_bytes()].concat();
        assert!(
            self.out.ends_with(&below),
            "the pinned view's restore is not last; the terminal showed at the end:\n{}",
            self.tail
        );
    }

    /// The exit code, the lock released and no process left.
    fn ended(&self, code: i32) {
        assert_eq!(
            self.code, code,
            "the exit code; the terminal showed at the end:\n{}",
            self.tail
        );
        assert!(self.locked_before, "the run held no lock when it was interrupted");
        assert!(!self.locked_after, "the lock is still there");
        assert_eq!(
            self.left,
            (Vec::new(), Vec::new()),
            "processes or process groups debaser started outlived it (of {:#?})",
            self.before
        );
    }
}

/// Sends the signal `how`, typing `nudge` 1 s later if debaser is still
/// there, and waits for the exit. `before` are the processes below debaser.
fn interrupt(w: &World, run: &mut Session, how: Send, mut before: Vec<Proc>, nudge: Option<&[u8]>) -> Interrupted {
    before.push(Proc {
        pid: run.pid,
        ppid: 0,
        pgid: run.pid,
        command: "debaser".into(),
    });
    let lock = w.dir().join("lock");
    let locked_before = lock.exists();
    let sent = Instant::now();
    how.to(run);
    if let Some(bytes) = nudge {
        run.read_for(Duration::from_secs(1));
        if !run.exited() {
            run.type_bytes(bytes);
        }
    }
    let (code, at) = run.finish(Duration::from_secs(120));
    Interrupted {
        code,
        out: run.output().to_vec(),
        tail: run.tail(),
        locked_before,
        locked_after: lock.exists(),
        left: left_after(&before, Duration::from_secs(5)),
        before,
        took: at.saturating_duration_since(sent),
    }
}

/// A build of the own branch `mine` whose `test` step writes
/// `<root>/marks/started` and then waits a minute, interrupted while the
/// step waits.
fn interrupt_a_step(live: bool, how: Send) -> Interrupted {
    interrupt_a_build(&["build"], live, how)
}

/// `interrupt_a_step` for the build `args`.
fn interrupt_a_build(args: &[&str], live: bool, how: Send) -> Interrupted {
    let s = subject();
    let mut w = s.world();
    w.own_branch("mine", "upstream/main", &change("mine.txt", "mine\n"))
        .unwrap();
    let marks = w.root.join("marks");
    std::fs::create_dir_all(&marks).unwrap();
    let script = format!("touch {}/started; sleep 60", quoted(&marks));
    w.apply(&Action::StubSteps(StubSteps {
        steps: BTreeMap::from([(
            "test".to_string(),
            StepChange {
                run: Some(vec!["sh".into(), "-c".into(), script]),
                ..Default::default()
            },
        )]),
        ..Default::default()
    }))
    .unwrap();
    s.ok(&w, &["add", "mine", "Mine"]);
    let mut run = Session::start(&w, &s, args, &view_env(live), 100, 40);
    let mut before = Vec::new();
    run.until("the waiting test step", Duration::from_secs(240), |run| {
        if !marks.join("started").exists() {
            return false;
        }
        before = descendants(run.pid);
        before.iter().any(|p| p.command == "sleep 60")
    });
    interrupt(&w, &mut run, how, before, None)
}

#[test]
fn ctrl_c_ends_a_live_build_with_130_and_restores_the_terminal() {
    interrupt_a_step(true, Send::CtrlC).check(130, true);
}

#[test]
fn sigterm_ends_a_live_build_with_143_and_restores_the_terminal() {
    interrupt_a_step(true, Send::Alone(libc::SIGTERM)).check(143, true);
}

#[test]
fn sighup_ends_a_live_build_with_129_and_restores_the_terminal() {
    interrupt_a_step(true, Send::Group(libc::SIGHUP)).check(129, true);
}

#[test]
fn ctrl_c_ends_a_pinned_live_build_with_130_and_puts_the_prompt_below_its_log() {
    interrupt_a_build(&["build", "--verbose"], true, Send::CtrlC).check_pinned(130, 40);
}

#[test]
fn sigterm_ends_a_pinned_live_build_with_143_and_puts_the_prompt_below_its_log() {
    interrupt_a_build(&["build", "--verbose"], true, Send::Alone(libc::SIGTERM)).check_pinned(143, 40);
}

#[test]
fn ctrl_c_ends_a_plain_build_on_a_terminal_with_130() {
    interrupt_a_step(false, Send::CtrlC).check(130, false);
}

#[test]
fn sigterm_ends_a_plain_build_on_a_terminal_with_143() {
    interrupt_a_step(false, Send::Alone(libc::SIGTERM)).check(143, false);
}

#[test]
fn sighup_ends_a_plain_build_on_a_terminal_with_129() {
    interrupt_a_step(false, Send::Group(libc::SIGHUP)).check(129, false);
}

/// A build of three patches whose last one's fetch hangs for a minute
/// (`remote_delay`), after an earlier build and a move of upstream, so a
/// reset would show; it gets SIGTERM (`how`) once that fetch is the only
/// thing running. It must end with 143 within 2 s and leave the build
/// directory (head, branch, files) and the clone as they were (spec edge
/// case "a fetch hangs").
fn sigterm_while_a_fetch_hangs(live: bool) -> Interrupted {
    a_fetch_hangs(live, Send::Group(libc::SIGTERM))
}

fn a_fetch_hangs(live: bool, how: Send) -> Interrupted {
    let s = subject();
    let mut w = s.world();
    w.pull_request("acme/widget", 1, &change("pr1.txt", "one\n")).unwrap();
    w.fork_branch("other/widget", "topic", &change("topic.txt", "topic\n"))
        .unwrap();
    w.fork_branch("slow/widget", "hang", &change("hang.txt", "hang\n"))
        .unwrap();
    w.use_stub_steps().unwrap();
    s.ok(&w, &["add", "#1", "--description", "about one"]);
    s.ok(&w, &["add", "other/widget:topic", "--description", "about topic"]);
    s.ok(&w, &["add", "slow/widget:hang", "--description", "about hang"]);
    s.ok(&w, &["build"]);
    w.upstream_moves(&change("later.txt", "later\n")).unwrap();
    w.apply(&Action::RemoteDelay(RemoteDelay {
        remote: "slow/widget".into(),
        ms: 60_000,
    }))
    .unwrap();
    let tree = w.root.join("clone-debaser");
    let state = |w: &World| {
        [
            w.git(&tree, &["rev-parse", "HEAD"]),
            w.git(&tree, &["symbolic-ref", "HEAD"]),
            w.git(&tree, &["status", "--porcelain", "--untracked-files=all"]),
            w.git(&w.clone, &["rev-parse", "HEAD"]),
            w.git(&w.clone, &["symbolic-ref", "HEAD"]),
            w.git(&w.clone, &["status", "--porcelain", "--untracked-files=all"]),
        ]
        .map(|r| r.unwrap_or_else(|e| panic!("{e}")))
    };
    let built = state(&w);
    let mut run = Session::start(&w, &s, &["build"], &view_env(live), 100, 40);
    let mut before = Vec::new();
    run.until("the hanging fetch alone", Duration::from_secs(240), |run| {
        let procs = descendants(run.pid);
        let Some(sleep) = procs.iter().find(|p| p.command.starts_with("sleep 60")) else {
            return false;
        };
        // The hanging fetch and the processes above it, and nothing else.
        let mut chain = vec![sleep.pid];
        let mut at = sleep.ppid;
        while at != run.pid {
            let Some(parent) = procs.iter().find(|p| p.pid == at) else {
                return false;
            };
            chain.push(parent.pid);
            at = parent.ppid;
        }
        let alone = procs.iter().all(|p| chain.contains(&p.pid));
        if alone {
            before = procs;
        }
        alone
    });
    let ended = interrupt(&w, &mut run, how, before, None);
    assert_eq!(
        state(&w),
        built,
        "the interrupted build changed the checkout or the build directory"
    );
    ended
}

#[test]
fn sigterm_while_a_fetch_hangs_ends_with_143_within_2_s_and_resets_nothing() {
    let ended = sigterm_while_a_fetch_hangs(false);
    ended.check(143, false);
    assert!(ended.took <= Duration::from_secs(2), "took {:?}", ended.took);
}

#[test]
fn sigterm_while_a_fetch_hangs_under_the_live_view_restores_the_terminal() {
    let ended = sigterm_while_a_fetch_hangs(true);
    ended.check(143, true);
    assert!(ended.took <= Duration::from_secs(2), "took {:?}", ended.took);
}

/// Ctrl-C and SIGHUP while a fetch hangs end the build with 130 and 129 and
/// take the fetch with them (spec edge case "a fetch hangs"). The fetch runs
/// in a process group of its own (T100), so the terminal's Ctrl-C reaches
/// debaser only, whose interruption kills the fetch's group.
#[test]
fn ctrl_c_and_sighup_while_a_fetch_hangs_end_with_130_and_129() {
    for (how, code) in [(Send::CtrlC, 130), (Send::Group(libc::SIGHUP), 129)] {
        let ended = a_fetch_hangs(false, how);
        ended.check(code, false);
        assert!(ended.took <= Duration::from_secs(2), "took {:?}", ended.took);
    }
}

/// SIGTERM to debaser alone, not to its process group: the fetch runs in a
/// process group of its own, which the interruption kills, so no git is left
/// behind (run 10's open point, T100). 0.1.x runs git in its own process group
/// and handles the signal only after the fetch returned, a minute later, so
/// this checks the port only.
#[test]
fn sigterm_to_debaser_alone_while_a_fetch_hangs_takes_the_fetch_with_it() {
    if subject().format == Format::V1 {
        eprintln!("skipped: 0.1.x handles a signal sent to it alone only after the fetch returns");
        return;
    }
    for live in [false, true] {
        let ended = a_fetch_hangs(live, Send::Alone(libc::SIGTERM));
        ended.check(143, live);
        assert!(ended.took <= Duration::from_secs(2), "took {:?}", ended.took);
    }
}

/// A build that asks whether to trust the recipe committed upstream gets
/// Ctrl-C while the question waits. 0.1.x asks with Bun's synchronous
/// `prompt()`, which keeps the thread that runs signal handlers blocked
/// until the read returns, so for a 0.1.x subject the test presses Enter
/// after 1 s; any other subject must exit without it.
fn ctrl_c_at_the_trust_question(live: bool) -> Interrupted {
    let s = subject();
    let mut w = s.world();
    w.own_branch("mine", "upstream/main", &change("mine.txt", "mine\n"))
        .unwrap();
    let steps = "[[steps]]\nname = \"test\"\nrun = [\"sh\", \"-c\", \"echo repo test\"]\n";
    w.apply(&Action::RepoRecipe(Variants {
        v1: format!("steps_replace = true\n\n{steps}"),
        v2: format!("version = 2\nreplace_steps = true\n\n{steps}"),
    }))
    .unwrap();
    s.ok(&w, &["add", "mine", "Mine"]);
    let mut run = Session::start(&w, &s, &["build"], &view_env(live), 100, 40);
    run.until("the trust question", Duration::from_secs(240), |run| {
        run.shows("Trust it? [y/N]")
    });
    // The question is up; give the reader a moment to wait for the answer.
    run.read_for(Duration::from_millis(300));
    let nudge: Option<&[u8]> = (s.format == Format::V1).then_some(b"\n");
    let before = descendants(run.pid);
    interrupt(&w, &mut run, Send::CtrlC, before, nudge)
}

#[test]
fn ctrl_c_at_the_trust_question_of_a_live_build_exits_130_and_restores_the_terminal() {
    ctrl_c_at_the_trust_question(true).check(130, true);
}

#[test]
fn ctrl_c_at_the_trust_question_of_a_plain_build_exits_130() {
    ctrl_c_at_the_trust_question(false).check(130, false);
}
