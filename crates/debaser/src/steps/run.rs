//! Running a step's command (port of `src/steps/run.ts`).
//!
//! 0.1.2's `runStep` also took a list of commands; every caller passed one, so
//! this takes one.

use std::fs::OpenOptions;
use std::io::Write;
use std::path::Path;
use std::time::Duration;

use crate::core::errors::Result;
use crate::core::json::js_number_string;
use crate::core::paths::Env;
use crate::proc::{Cmd, Drain, Echo, spawn_group};

/// Where and how a step runs.
pub struct StepRun<'a> {
    pub cwd: &'a Path,
    pub log: &'a Path,
    pub env: &'a Env,
    pub echo: Option<Echo<'a>>,
    /// Seconds before the step is killed and counted as failing.
    pub timeout: Option<f64>,
}

fn append(log: &Path, bytes: &[u8]) {
    // 0.1.2 appended inside a pump whose errors were swallowed.
    if let Ok(mut f) = OpenOptions::new().append(true).create(true).open(log) {
        let _ = f.write_all(bytes);
    }
}

/// Runs `cmd`, copying its output to the log (started afresh) and to `echo`;
/// true when it passed. A command that runs past the timeout is killed with
/// its process group and counts as failing.
pub fn run_step(cmd: &[String], o: &StepRun) -> Result<bool> {
    if let Some(dir) = o.log.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(o.log, "")?;
    run_one(cmd, o)
}

fn run_one(cmd: &[String], o: &StepRun) -> Result<bool> {
    append(o.log, format!("$ {}\n", cmd.join(" ")).as_bytes());
    let Some(program) = cmd.first() else {
        append(o.log, b"no command\n");
        return Ok(false);
    };
    let spawned = spawn_group(&Cmd::new(program).args(&cmd[1..]).cwd(o.cwd).env_clear().envs(o.env));
    let mut child = match spawned {
        Ok(child) => child,
        Err(e) => {
            append(o.log, format!("{e}\n").as_bytes());
            return Ok(false);
        }
    };
    let drain = Drain {
        timeout: o.timeout.and_then(|t| Duration::try_from_secs_f64(t).ok()),
        kill_after_exit: false,
        // Children left behind may hold the output open; don't wait for them long.
        grace: Duration::from_secs(2),
        grace_timed_out: Duration::from_millis(200),
    };
    let mut log = OpenOptions::new().append(true).open(o.log)?;
    let end = child.drain(&drain, |chunk| {
        let _ = log.write_all(&chunk.bytes);
        if let Some(echo) = o.echo {
            echo(&chunk.bytes);
        }
    })?;
    if end.timed_out {
        let seconds = o.timeout.map(js_number_string).unwrap_or_default();
        append(
            o.log,
            format!("\n(killed after {seconds}s: the step timed out)\n").as_bytes(),
        );
    }
    Ok(!end.timed_out && end.exited() == 0)
}

/// Names what to run the second time from the first failure's log, or `None` for all of it.
pub type Again<'a> = &'a dyn Fn(&str) -> Result<Option<Vec<String>>>;

/// How a step run with one retry came out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tried {
    pub ok: bool,
    /// Only the second run passed.
    pub flaky: bool,
}

/// Runs a step, and once more when it fails, so a flaky failure isn't taken
/// for a broken step; the first failure's output is kept at `keep`. `again`
/// names what to run the second time from the first failure's log (only the
/// failed tests), or `None` for all of it.
pub fn run_with_retry(
    cmd: &[String],
    o: &StepRun,
    keep: &Path,
    on_retry: Option<&dyn Fn()>,
    again: Option<Again>,
) -> Result<Tried> {
    if run_step(cmd, o)? {
        return Ok(Tried { ok: true, flaky: false });
    }
    std::fs::copy(o.log, keep)?;
    if let Some(on_retry) = on_retry {
        on_retry();
    }
    let second = match again {
        Some(again) => again(&String::from_utf8_lossy(&std::fs::read(keep)?))?,
        None => None,
    };
    if run_step(second.as_deref().unwrap_or(cmd), o)? {
        return Ok(Tried { ok: true, flaky: true });
    }
    let _ = std::fs::remove_file(keep);
    Ok(Tried {
        ok: false,
        flaky: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::path::PathBuf;
    use std::sync::Mutex;

    struct Scratch(PathBuf);
    impl Scratch {
        fn new(tag: &str) -> Scratch {
            let p = std::env::temp_dir().join(format!("debaser-steprun-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&p);
            std::fs::create_dir_all(&p).unwrap();
            Scratch(p)
        }
    }
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn sh(script: &str) -> Vec<String> {
        vec!["sh".into(), "-c".into(), script.into()]
    }

    fn env() -> Env {
        let mut env = Env::new();
        env.insert("PATH".into(), "/usr/bin:/bin".into());
        env.insert("ONLY".into(), "this".into());
        env
    }

    #[test]
    fn a_step_logs_its_command_and_output_and_passes_on_exit_0() {
        let s = Scratch::new("pass");
        let log = s.0.join("steps/test.log");
        let echoed = Mutex::new(Vec::new());
        let echo = |b: &[u8]| echoed.lock().unwrap().extend_from_slice(b);
        let env = env();
        let o = StepRun {
            cwd: &s.0,
            log: &log,
            env: &env,
            echo: Some(&echo),
            timeout: None,
        };
        assert!(run_step(&sh("echo out; echo $ONLY $HOME >&2"), &o).unwrap());
        // stdout and stderr come through separate pipes: their order is not fixed.
        let text = std::fs::read_to_string(&log).unwrap();
        let output = text
            .strip_prefix("$ sh -c echo out; echo $ONLY $HOME >&2\n")
            .unwrap_or_else(|| panic!("{text}"));
        assert!(["out\nthis\n", "this\nout\n"].contains(&output), "{text}");
        assert_eq!(String::from_utf8(echoed.lock().unwrap().clone()).unwrap(), output);
        assert!(!run_step(&sh("exit 1"), &o).unwrap());
        // The log starts afresh for every run.
        assert_eq!(std::fs::read_to_string(&log).unwrap(), "$ sh -c exit 1\n");
    }

    #[test]
    fn a_step_that_cannot_start_fails_with_the_reason_in_its_log() {
        let s = Scratch::new("missing");
        let log = s.0.join("test.log");
        let env = env();
        let o = StepRun {
            cwd: &s.0,
            log: &log,
            env: &env,
            echo: None,
            timeout: None,
        };
        assert!(!run_step(&["no-such-tool-x".to_string()], &o).unwrap());
        let text = std::fs::read_to_string(&log).unwrap();
        assert!(
            text.starts_with("$ no-such-tool-x\ncannot run no-such-tool-x"),
            "{text}"
        );
    }

    #[test]
    fn a_step_past_its_timeout_is_killed_and_fails() {
        let s = Scratch::new("timeout");
        let log = s.0.join("test.log");
        let env = env();
        let o = StepRun {
            cwd: &s.0,
            log: &log,
            env: &env,
            echo: None,
            // Long enough for the shell to start and print under load.
            timeout: Some(1.0),
        };
        let started = std::time::Instant::now();
        assert!(!run_step(&sh("echo started; sleep 30"), &o).unwrap());
        assert!(started.elapsed() < Duration::from_secs(5));
        assert!(
            std::fs::read_to_string(&log)
                .unwrap()
                .ends_with("started\n\n(killed after 1s: the step timed out)\n")
        );
    }

    #[test]
    fn a_failure_runs_once_more_and_a_pass_the_second_time_is_flaky() {
        let s = Scratch::new("retry");
        let log = s.0.join("steps/test.log");
        let keep = s.0.join("steps/test-flaky-1.log");
        let env = env();
        let o = StepRun {
            cwd: &s.0,
            log: &log,
            env: &env,
            echo: None,
            timeout: None,
        };
        let retried = Cell::new(0);
        let on_retry = || retried.set(retried.get() + 1);
        // Fails the first time only: a marker file tells the runs apart.
        let flaky = sh("if [ -e ran ]; then echo second; else touch ran; echo 'fail a.test.ts'; exit 1; fi");
        let narrowed = |first: &str| -> Result<Option<Vec<String>>> {
            assert!(first.contains("fail a.test.ts"));
            Ok(None)
        };
        let tried = run_with_retry(&flaky, &o, &keep, Some(&on_retry), Some(&narrowed)).unwrap();
        assert_eq!(tried, Tried { ok: true, flaky: true });
        assert_eq!(retried.get(), 1);
        assert!(std::fs::read_to_string(&keep).unwrap().contains("fail a.test.ts"));
        assert!(std::fs::read_to_string(&log).unwrap().ends_with("second\n"));

        // The second run is what `again` names; a second failure drops the kept log.
        let again = |_: &str| -> Result<Option<Vec<String>>> { Ok(Some(sh("echo narrowed; exit 1"))) };
        let tried = run_with_retry(&sh("exit 1"), &o, &keep, None, Some(&again)).unwrap();
        assert_eq!(
            tried,
            Tried {
                ok: false,
                flaky: false
            }
        );
        assert!(!keep.exists());
        assert_eq!(
            std::fs::read_to_string(&log).unwrap(),
            "$ sh -c echo narrowed; exit 1\nnarrowed\n"
        );
        assert_eq!(
            run_with_retry(&sh("true"), &o, &keep, None, None).unwrap(),
            Tried { ok: true, flaky: false }
        );
    }
}
