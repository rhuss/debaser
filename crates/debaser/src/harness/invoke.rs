//! Running the harness once (port of `src/harness/invoke.ts`).

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::core::clock::monotonic_ms;
use crate::core::errors::Result;
use crate::core::json::js_number_string;
use crate::core::paths::Env;
use crate::core::runstate::HarnessTask;
use crate::core::text::{js_round, js_trim, utf16_len};
use crate::harness::select::{Harness, executable};
use crate::plugins::harness::{Feed, HarnessKind, Usage, registry};
use crate::proc::{Cmd, Drain, Echo, Stream, spawn_group};

/// A finished call: its exit code (`None` when it timed out or could not run),
/// the last line it printed, its log, its tokens and any in-stream failure the
/// adapter saw.
#[derive(Debug, Clone, PartialEq)]
pub struct Call {
    pub timed_out: bool,
    pub code: Option<i32>,
    pub tail: String,
    pub log: String,
    pub usage: Option<Usage>,
    pub failed: Option<String>,
    pub not_executable: bool,
}

/// Where and how a call runs.
pub struct Invoke<'a> {
    pub cwd: &'a Path,
    /// The checkout a relative harness command is found in.
    pub repo: &'a Path,
    /// The prompt, log and stream files go to `<report_dir>/prompts`.
    pub report_dir: &'a str,
    /// The call's number in the run, naming its files.
    pub number: u32,
    pub env: &'a Env,
    pub echo: Option<Echo<'a>>,
    pub on_activity: Option<&'a dyn Fn(&str)>,
}

fn append(file: &mut File, bytes: &[u8]) {
    // 0.1.2 appended inside a pump whose errors were swallowed.
    let _ = file.write_all(bytes);
}

/// A harness call's files in `<report_dir>/prompts`: its prompt, its readable
/// log, and the raw stream of a streaming adapter.
pub struct CallFiles {
    pub prompt: PathBuf,
    pub log: PathBuf,
    pub raw: PathBuf,
}

/// The files of call `number` of `task`: `prompts/NN-<task>.{md,log,jsonl}`.
pub fn call_files(report_dir: &str, number: u32, task: HarnessTask) -> CallFiles {
    let base = Path::new(report_dir)
        .join("prompts")
        .join(format!("{number:02}-{}", task.as_str()));
    let with = |ext: &str| -> PathBuf {
        let mut p = base.clone().into_os_string();
        p.push(ext);
        PathBuf::from(p)
    };
    CallFiles {
        prompt: with(".md"),
        log: with(".log"),
        raw: with(".jsonl"),
    }
}

/// Runs the harness once on `text` (FR-017, FR-018, FR-021): the prompt goes
/// to a file named by `{prompt_file}` and by `DEBASER_PROMPT`; stdin is closed.
/// The adapter adds its streaming flags and turns the stream into readable log
/// text, activity and tokens; for a streaming adapter the raw stream is kept
/// as `.jsonl`. The harness runs in its own process group, which a timeout, the
/// end of the call or an interruption ends as a whole.
pub fn invoke(h: &Harness, task: HarnessTask, text: &str, o: &Invoke) -> Result<Call> {
    let dir = Path::new(o.report_dir).join("prompts");
    let CallFiles { prompt, log, raw } = call_files(o.report_dir, o.number, task);
    let log_text = log.display().to_string();
    let adapter = registry::get(&h.kind)
        .or_else(|| registry::get("plain"))
        .expect("the plain adapter exists");
    let streaming = adapter.kind() != HarnessKind::Plain;
    std::fs::create_dir_all(&dir)?;
    std::fs::write(&prompt, text)?;
    let Some(exe) = executable(&h.command, o.repo, o.env) else {
        std::fs::write(&log, format!("$ {}\nnot executable\n", h.command.join(" ")))?;
        return Ok(Call {
            timed_out: false,
            code: None,
            tail: "not executable".into(),
            log: log_text,
            usage: None,
            failed: None,
            not_executable: true,
        });
    };
    let prompt_text = prompt.display().to_string();
    let full: Vec<String> = std::iter::once(exe.display().to_string())
        .chain(h.command.iter().skip(1).cloned())
        .map(|arg| arg.replace("{prompt_file}", &prompt_text))
        .collect();
    let cmd = adapter.args(&full);
    let mut parser = adapter.parser();
    std::fs::write(&log, format!("$ {}\n", cmd.join(" ")))?;
    let mut log_file = OpenOptions::new().append(true).open(&log)?;
    let mut raw_file = if streaming {
        std::fs::write(&raw, "")?;
        Some(OpenOptions::new().append(true).open(&raw)?)
    } else {
        None
    };
    let mut child = spawn_group(
        &Cmd::new(&cmd[0])
            .args(&cmd[1..])
            .cwd(o.cwd)
            .env_clear()
            .envs(o.env)
            // The built-in call's env pins what the working tree may load
            // (opencode's project config); it overrides the inherited one.
            .envs(&h.env)
            .env("DEBASER_TASK", task.as_str())
            .env("DEBASER_PROMPT", &prompt_text),
    )?;
    let readable = |log_file: &mut File, parsed: Feed| {
        if !parsed.text.is_empty() {
            let lines: String = parsed.text.iter().map(|l| format!("{l}\n")).collect();
            append(log_file, lines.as_bytes());
            if let Some(echo) = o.echo {
                echo(lines.as_bytes());
            }
        }
        if let Some(on_activity) = o.on_activity {
            for line in &parsed.activity {
                on_activity(line);
            }
        }
    };
    let drain = Drain {
        timeout: Duration::try_from_secs_f64(h.timeout).ok(),
        kill_after_exit: true,
        grace: Duration::from_secs(1),
        grace_timed_out: Duration::from_secs(1),
    };
    let end = child.drain(&drain, |chunk| match chunk.stream {
        Stream::Stdout => {
            if let Some(raw) = raw_file.as_mut() {
                append(raw, &chunk.bytes);
            }
            let parsed = parser.feed(&chunk.bytes);
            readable(&mut log_file, parsed);
        }
        Stream::Stderr => {
            append(&mut log_file, &chunk.bytes);
            if let Some(echo) = o.echo {
                echo(&chunk.bytes);
            }
        }
    })?;
    // A last line that ended without a newline.
    let rest = parser.flush();
    readable(&mut log_file, rest);
    let tail = last_line(&String::from_utf8_lossy(&std::fs::read(&log)?));
    let code = (!end.timed_out).then(|| end.exited());
    append(
        &mut log_file,
        if end.timed_out {
            format!("\n(killed after {}s)\n", js_number_string(h.timeout))
        } else {
            format!("\n(exit {})\n", end.exited())
        }
        .as_bytes(),
    );
    Ok(Call {
        timed_out: end.timed_out,
        code,
        tail,
        log: log_text,
        usage: parser.usage(),
        failed: parser.failed().map(String::from),
        not_executable: false,
    })
}

/// The last non-empty line a call printed, after the command line the log
/// starts with, cut to 200 UTF-16 units.
fn last_line(log: &str) -> String {
    let line = log
        .split('\n')
        .skip(1)
        .filter(|l| !js_trim(l).is_empty())
        .last()
        .map(js_trim)
        .unwrap_or("");
    if utf16_len(line) <= 200 {
        return line.to_string();
    }
    let mut cut = String::new();
    let mut units = 0;
    for c in line.chars() {
        units += c.len_utf16();
        if units > 199 {
            break;
        }
        cut.push(c);
    }
    cut + "…"
}

/// Seconds since a [`monotonic_ms`] reading, to a tenth.
pub fn since(started: u64) -> f64 {
    js_round(monotonic_ms().saturating_sub(started) as f64 / 100.0) as f64 / 10.0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proc::which_in;
    use std::sync::Mutex;

    struct Scratch(PathBuf);
    impl Scratch {
        fn new(tag: &str) -> Scratch {
            let p = std::env::temp_dir().join(format!("debaser-invoke-{tag}-{}", std::process::id()));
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

    fn env() -> Env {
        let mut env = Env::new();
        env.insert("PATH".into(), "/usr/bin:/bin".into());
        env
    }

    fn harness(script: &str, kind: &str, timeout: f64) -> Harness {
        Harness {
            command: vec![
                "sh".into(),
                "-c".into(),
                script.into(),
                "harness".into(),
                "{prompt_file}".into(),
            ],
            kind: kind.into(),
            env: Env::new(),
            timeout,
            attempts: 3,
        }
    }

    #[test]
    fn a_plain_call_gets_the_prompt_file_and_task_and_logs_its_output() {
        let s = Scratch::new("plain");
        let report = s.0.display().to_string();
        let echoed = Mutex::new(Vec::new());
        let echo = |b: &[u8]| echoed.lock().unwrap().extend_from_slice(b);
        let call = invoke(
            &harness(
                r#"echo "task $DEBASER_TASK"; cat "$1"; test "$1" = "$DEBASER_PROMPT" && echo same; echo oops >&2; exit 2"#,
                "plain",
                60.0,
            ),
            HarnessTask::RebaseCheck,
            "fix it\n",
            &Invoke {
                cwd: &s.0,
                repo: &s.0,
                report_dir: &report,
                number: 3,
                env: &env(),
                echo: Some(&echo),
                on_activity: None,
            },
        )
        .unwrap();
        let prompts = s.0.join("prompts");
        assert_eq!(call.log, prompts.join("03-rebase-check.log").display().to_string());
        assert_eq!(
            std::fs::read_to_string(prompts.join("03-rebase-check.md")).unwrap(),
            "fix it\n"
        );
        assert!(!prompts.join("03-rebase-check.jsonl").exists());
        assert_eq!(call.code, Some(2));
        assert!(!call.timed_out);
        assert_eq!(call.usage, None);
        let log = std::fs::read_to_string(&call.log).unwrap();
        let prompt = prompts.join("03-rebase-check.md").display().to_string();
        // `sh` is found on the PATH: /bin/sh, or /usr/bin/sh where /usr/bin has one.
        let shell = which_in("sh", &env()["PATH"]).unwrap().display().to_string();
        let head = format!("$ {shell} -c ");
        assert!(log.starts_with(&head), "{log}");
        let command = format!("harness {prompt}\n");
        let at = log.find(&command).unwrap_or_else(|| panic!("{log}")) + command.len();
        let output = log[at..]
            .strip_suffix("\n(exit 2)\n")
            .unwrap_or_else(|| panic!("{log}"));
        // stdout and stderr come through separate pipes: the stderr line may come
        // anywhere between the stdout chunks, which keep their order.
        assert_eq!(
            output.replacen("oops\n", "", 1),
            "task rebase-check\nfix it\nsame\n",
            "{log}"
        );
        assert!(output.contains("oops\n"), "{log}");
        assert_eq!(call.tail, output.trim_end().rsplit('\n').next().unwrap());
        assert_eq!(String::from_utf8(echoed.lock().unwrap().clone()).unwrap(), output);
    }

    #[test]
    fn a_call_env_arrives_and_overrides_the_inherited_one() {
        let s = Scratch::new("call-env");
        let report = s.0.display().to_string();
        let mut inherited = env();
        inherited.insert("OPENCODE_CONFIG_PROJECT_DISABLE".into(), "0".into());
        // The built-in call's env overrides the inherited value, so the tree's
        // config stays disabled even when the user's environment says no.
        let mut builtin_opencode = harness(r#"test "$OPENCODE_CONFIG_PROJECT_DISABLE" = 1"#, "opencode", 60.0);
        builtin_opencode
            .env
            .insert("OPENCODE_CONFIG_PROJECT_DISABLE".into(), "1".into());
        let call = invoke(
            &builtin_opencode,
            HarnessTask::Check,
            "p",
            &Invoke {
                cwd: &s.0,
                repo: &s.0,
                report_dir: &report,
                number: 1,
                env: &inherited,
                echo: None,
                on_activity: None,
            },
        )
        .unwrap();
        assert_eq!(
            call.code,
            Some(0),
            "the built-in opencode call sets OPENCODE_CONFIG_PROJECT_DISABLE=1 in the child"
        );
        // A custom command under kind opencode runs without the built-in call's
        // env: the inherited value reaches the child, not the pin.
        let call = invoke(
            &harness(r#"test "$OPENCODE_CONFIG_PROJECT_DISABLE" = 0"#, "opencode", 60.0),
            HarnessTask::Check,
            "p",
            &Invoke {
                cwd: &s.0,
                repo: &s.0,
                report_dir: &report,
                number: 2,
                env: &inherited,
                echo: None,
                on_activity: None,
            },
        )
        .unwrap();
        assert_eq!(
            call.code,
            Some(0),
            "a custom command under kind opencode keeps the inherited environment"
        );
        // A call without its own env keeps the inherited one.
        let call = invoke(
            &harness(r#"test "$OPENCODE_CONFIG_PROJECT_DISABLE" = 1"#, "plain", 60.0),
            HarnessTask::Check,
            "p",
            &Invoke {
                cwd: &s.0,
                repo: &s.0,
                report_dir: &report,
                number: 3,
                env: &inherited,
                echo: None,
                on_activity: None,
            },
        )
        .unwrap();
        assert_eq!(call.code, Some(1), "a call without its own env keeps the inherited one");
    }

    #[test]
    fn a_streaming_call_keeps_the_raw_stream_and_reads_activity_and_usage() {
        let s = Scratch::new("stream");
        let report = s.0.display().to_string();
        let activity = Mutex::new(Vec::new());
        let on_activity = |l: &str| activity.lock().unwrap().push(l.to_string());
        let script = r#"printf '%s\n' '{"type":"assistant","message":{"content":[{"type":"text","text":"done"}],"usage":{"input_tokens":5,"output_tokens":7}}}'; printf '{"type":"result","usage":{"input_tokens":5,"output_tokens":7}}'"#;
        let call = invoke(
            &harness(script, "claude", 60.0),
            HarnessTask::Check,
            "p",
            &Invoke {
                cwd: &s.0,
                repo: &s.0,
                report_dir: &report,
                number: 12,
                env: &env(),
                echo: None,
                on_activity: Some(&on_activity),
            },
        )
        .unwrap();
        let raw = std::fs::read_to_string(s.0.join("prompts/12-check.jsonl")).unwrap();
        assert!(raw.starts_with(r#"{"type":"assistant""#));
        assert!(raw.ends_with(r#""output_tokens":7}}"#));
        assert_eq!(call.code, Some(0));
        assert!(call.usage.is_some());
        let log = std::fs::read_to_string(&call.log).unwrap();
        assert!(log.contains("done\n"), "{log}");
    }

    #[test]
    fn a_call_past_its_timeout_is_killed_with_its_group() {
        let s = Scratch::new("timeout");
        let report = s.0.display().to_string();
        // `$1` is the prompt file, in the call's prompts directory.
        let pids = s.0.join("prompts/grandchild");
        let script = r#"echo working; sleep 30 & echo $! > "${1%/*}/grandchild"; sleep 30"#;
        let started = std::time::Instant::now();
        let call = invoke(
            // Long enough for the shell to start and note the pid under load.
            &harness(script, "plain", 1.0),
            HarnessTask::Conflict,
            "p",
            &Invoke {
                cwd: &s.0,
                repo: &s.0,
                report_dir: &report,
                number: 1,
                env: &env(),
                echo: None,
                on_activity: None,
            },
        )
        .unwrap();
        assert!(started.elapsed() < Duration::from_secs(5));
        assert!(call.timed_out);
        assert_eq!(call.code, None);
        assert_eq!(call.tail, "working");
        assert!(
            std::fs::read_to_string(&call.log)
                .unwrap()
                .ends_with("working\n\n(killed after 1s)\n")
        );
        // The whole group went, the call's leftover too.
        let pid: i32 = std::fs::read_to_string(&pids).unwrap().trim().parse().unwrap();
        // SAFETY: signal 0 only checks the process exists.
        let alive = || unsafe { libc::kill(pid, 0) == 0 };
        assert!(
            (0..50).any(|_| {
                std::thread::sleep(Duration::from_millis(20));
                !alive()
            }),
            "the harness's leftover {pid} survived the timeout"
        );
    }

    #[test]
    fn a_harness_that_cannot_run_is_logged_as_not_executable() {
        let s = Scratch::new("missing");
        let report = s.0.display().to_string();
        let h = Harness {
            command: vec!["./missing-agent".into(), "-p".into()],
            kind: "plain".into(),
            env: Env::new(),
            timeout: 60.0,
            attempts: 3,
        };
        let call = invoke(
            &h,
            HarnessTask::Acceptance,
            "p",
            &Invoke {
                cwd: &s.0,
                repo: &s.0,
                report_dir: &report,
                number: 1,
                env: &env(),
                echo: None,
                on_activity: None,
            },
        )
        .unwrap();
        assert!(call.not_executable);
        assert_eq!(call.code, None);
        assert_eq!(call.tail, "not executable");
        assert_eq!(
            std::fs::read_to_string(&call.log).unwrap(),
            "$ ./missing-agent -p\nnot executable\n"
        );
    }

    #[test]
    fn a_calls_files_are_named_by_its_number_and_task() {
        let f = call_files("/r", 3, HarnessTask::Acceptance);
        assert_eq!(f.prompt, PathBuf::from("/r/prompts/03-acceptance.md"));
        assert_eq!(f.log, PathBuf::from("/r/prompts/03-acceptance.log"));
        assert_eq!(f.raw, PathBuf::from("/r/prompts/03-acceptance.jsonl"));
        let f = call_files("/r", 12, HarnessTask::RebaseConflict);
        assert_eq!(f.log, PathBuf::from("/r/prompts/12-rebase-conflict.log"));
    }

    #[test]
    fn the_tail_is_the_last_printed_line_cut_to_200_units() {
        assert_eq!(last_line("$ cmd\nfirst\n  last  \n\n"), "last");
        assert_eq!(last_line("$ only the command\n"), "");
        let long = "x".repeat(250);
        let cut = last_line(&format!("$ c\n{long}\n"));
        assert_eq!(cut, format!("{}…", "x".repeat(199)));
    }
}
