//! Which harness runs a task (port of `src/harness/select.ts`).

use std::ffi::CString;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use crate::core::context::Context;
use crate::core::errors::Result;
use crate::core::patchlist::HarnessConfig;
use crate::core::paths::{Env, resolve};
use crate::proc::which_in;

/// A harness task as the patch list's `harness.tasks` names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Task {
    Conflict,
    Check,
    Acceptance,
    Rebase,
}

impl Task {
    pub fn as_str(self) -> &'static str {
        match self {
            Task::Conflict => "conflict",
            Task::Check => "check",
            Task::Acceptance => "acceptance",
            Task::Rebase => "rebase",
        }
    }
}

/// A harness ready to run for one task: its command, adapter kind and limits.
#[derive(Debug, Clone, PartialEq)]
pub struct Harness {
    pub command: Vec<String>,
    pub kind: String,
    pub timeout_seconds: f64,
    pub attempts: u32,
}

/// The configured harness for a task (FR-023): the task's own, else the
/// top-level one; `None` without any. Limits always come from the top level.
pub fn configured(h: Option<&HarnessConfig>, task: Task) -> Option<Harness> {
    let h = h?;
    let own = h.tasks.as_ref().and_then(|t| t.get(task.as_str()));
    let kind = match own {
        Some(own) => own.kind.clone().unwrap_or_else(|| "plain".into()),
        None => h.command.kind.clone().unwrap_or_else(|| "plain".into()),
    };
    Some(Harness {
        command: own.map_or_else(|| h.command.command.clone(), |o| o.command.clone()),
        kind,
        timeout_seconds: h.timeout_seconds.unwrap_or(900.0),
        attempts: h.attempts.unwrap_or(3) as u32,
    })
}

/// Whether the file at `path` may be executed (`access(X_OK)`).
fn can_execute(path: &Path) -> bool {
    let Ok(c) = CString::new(path.as_os_str().as_bytes()) else {
        return false;
    };
    // SAFETY: `c` is a valid NUL-terminated string for the duration of the call.
    unsafe { libc::access(c.as_ptr(), libc::X_OK) == 0 }
}

/// The harness executable, or `None` when it can't be run: a path (with a
/// slash) relative to `repo`, else the name looked up on `env`'s `PATH`.
pub fn executable(command: &[String], repo: &Path, env: &Env) -> Option<PathBuf> {
    let exe = command.first().filter(|e| !e.is_empty())?;
    if exe.contains('/') {
        let path = resolve(repo, Path::new(exe));
        return can_execute(&path).then_some(path);
    }
    which_in(exe, env.get("PATH").map(String::as_str).unwrap_or(""))
}

/// The harness for `task` when it can run; one that isn't executable is a
/// warning (once per command) and counts as none (FR-013).
pub fn harness_for(ctx: &Context, task: Task) -> Result<Option<Harness>> {
    let Some(h) = configured(ctx.list_of()?.harness.as_ref(), task) else {
        return Ok(None);
    };
    if executable(&h.command, &ctx.repo, &ctx.env).is_some() {
        return Ok(Some(h));
    }
    let first = h.command.first().cloned().unwrap_or_default();
    let new = ctx
        .harness_warned
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(first.clone());
    if new {
        ctx.progress(&format!(
            "warning: harness {first} is not executable; continuing without it"
        ));
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::patchlist::{HarnessCommand, HarnessTasks};

    fn v(args: &[&str]) -> Vec<String> {
        args.iter().map(|s| s.to_string()).collect()
    }

    fn config(kind: Option<&str>, tasks: Option<HarnessTasks>) -> HarnessConfig {
        HarnessConfig {
            command: HarnessCommand {
                command: v(&["claude", "-p"]),
                kind: kind.map(String::from),
            },
            timeout_seconds: None,
            attempts: None,
            tasks,
        }
    }

    #[test]
    fn a_task_takes_its_own_command_else_the_top_level_one_with_top_level_limits() {
        assert_eq!(configured(None, Task::Check), None);
        let top = config(Some("claude"), None);
        assert_eq!(
            configured(Some(&top), Task::Check),
            Some(Harness {
                command: v(&["claude", "-p"]),
                kind: "claude".into(),
                timeout_seconds: 900.0,
                attempts: 3,
            })
        );
        let mut own = config(
            Some("claude"),
            Some(HarnessTasks {
                conflict: Some(HarnessCommand {
                    command: v(&["./resolve.sh"]),
                    kind: None,
                }),
                ..HarnessTasks::default()
            }),
        );
        own.timeout_seconds = Some(60.0);
        own.attempts = Some(1);
        // A task's own command without a kind is plain, whatever the top level says.
        assert_eq!(
            configured(Some(&own), Task::Conflict),
            Some(Harness {
                command: v(&["./resolve.sh"]),
                kind: "plain".into(),
                timeout_seconds: 60.0,
                attempts: 1,
            })
        );
        assert_eq!(configured(Some(&own), Task::Acceptance).unwrap().kind, "claude");
        assert_eq!(
            configured(Some(&config(None, None)), Task::Rebase).unwrap().kind,
            "plain"
        );
    }

    #[test]
    fn the_executable_is_a_path_from_the_checkout_or_a_name_on_the_path() {
        let mut env = Env::new();
        env.insert("PATH".into(), "/nonexistent:/bin".into());
        assert_eq!(
            executable(&v(&["sh", "-c"]), Path::new("/"), &env),
            Some(PathBuf::from("/bin/sh"))
        );
        assert_eq!(executable(&v(&["sh"]), Path::new("/"), &Env::new()), None);
        assert_eq!(
            executable(&v(&["../bin/sh"]), Path::new("/usr"), &env),
            Some(PathBuf::from("/bin/sh"))
        );
        assert_eq!(executable(&v(&["./missing.sh"]), Path::new("/"), &env), None);
        assert_eq!(executable(&[], Path::new("/"), &env), None);
    }
}
