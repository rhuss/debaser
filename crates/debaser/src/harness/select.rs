//! Which harness runs a task (port of `src/harness/select.ts`).

use std::ffi::CString;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use crate::core::context::Context;
use crate::core::duration;
use crate::core::errors::Result;
use crate::core::patchlist::{DEFAULT_ATTEMPTS, HarnessConfig};
use crate::core::paths::{Env, resolve};
use crate::harness::profiles;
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
    /// Env vars the call adds to the child's environment: the built-in call's
    /// ([`profiles::builtin_env`]); a custom command runs with none.
    pub env: Env,
    /// Seconds, parsed from the patch list's duration.
    pub timeout: f64,
    pub attempts: u32,
}

/// The configured harness for a task (FR-023): the task's own, else the
/// top-level one; `None` without any. A task entry that sets neither kind nor
/// command counts as none, so the top-level one applies. Limits always come
/// from the top level.
///
/// A command wins; otherwise the kind's built-in call applies. `plain` without
/// a command and a top level with neither kind nor command mean no agent.
pub fn configured(h: Option<&HarnessConfig>, task: Task) -> Option<Harness> {
    let h = h?;
    let own = h
        .tasks
        .as_ref()
        .and_then(|t| t.get(task.as_str()))
        .filter(|own| own.kind.is_some() || own.command.is_some());
    // Whether the command is the kind's built-in call: only that call carries
    // the built-in env, so a custom command stays untouched by it.
    let (kind, command, builtin) = match own {
        Some(own) => {
            let kind = own.kind.clone().unwrap_or_else(|| "plain".into());
            match &own.command {
                Some(command) => (kind, command.clone(), false),
                None => (kind.clone(), profiles::builtin(&kind)?, true),
            }
        }
        None => {
            let kind = h.command.kind.clone().unwrap_or_else(|| "plain".into());
            match &h.command.command {
                Some(command) => (kind, command.clone(), false),
                None => (kind.clone(), profiles::builtin(&kind)?, true),
            }
        }
    };
    Some(Harness {
        command,
        env: if builtin {
            profiles::builtin_env(&kind)
        } else {
            Env::new()
        },
        kind,
        timeout: h.timeout.as_ref().map_or(duration::DEFAULT_SECONDS, duration::seconds) as f64,
        // The loader caps attempts at `u32::MAX`; never wrap to zero.
        attempts: u32::try_from(h.attempts.unwrap_or(DEFAULT_ATTEMPTS)).unwrap_or(u32::MAX),
    })
}

/// The top-level call a harness expands to, without task overrides: the
/// command when one is set, else the kind's built-in call, else none. The
/// built-in call carries its env ([`profiles::builtin_env`]); a custom command
/// carries none, so what a stop renders by hand matches the automatic call.
pub fn configured_call(h: &HarnessConfig) -> Option<(Vec<String>, Env)> {
    if let Some(command) = &h.command.command {
        return Some((command.clone(), Env::new()));
    }
    let kind = h.command.kind.as_deref()?;
    Some((profiles::builtin(kind)?, profiles::builtin_env(kind)))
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
    use crate::core::duration::Timeout;
    use crate::core::patchlist::{HarnessCommand, HarnessTasks};

    fn v(args: &[&str]) -> Vec<String> {
        args.iter().map(|s| s.to_string()).collect()
    }

    fn config(kind: Option<&str>, tasks: Option<HarnessTasks>) -> HarnessConfig {
        HarnessConfig {
            command: HarnessCommand {
                command: Some(v(&["claude", "-p"])),
                kind: kind.map(String::from),
            },
            timeout: None,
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
                env: Env::new(),
                timeout: 900.0,
                attempts: 3,
            })
        );
        let mut own = config(
            Some("claude"),
            Some(HarnessTasks {
                conflict: Some(HarnessCommand {
                    command: Some(v(&["./resolve.sh"])),
                    kind: None,
                }),
                ..HarnessTasks::default()
            }),
        );
        own.timeout = Some(Timeout::Text("1m".into()));
        own.attempts = Some(1);
        // A task's own command without a kind is plain, whatever the top level says.
        assert_eq!(
            configured(Some(&own), Task::Conflict),
            Some(Harness {
                command: v(&["./resolve.sh"]),
                kind: "plain".into(),
                env: Env::new(),
                timeout: 60.0,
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
    fn a_known_kind_with_no_command_expands_to_its_builtin_call_and_a_command_wins() {
        // Every named agent's built-in call, in order, with the built-in env.
        for kind in ["claude", "codex", "pi", "opencode"] {
            let mut h = config(None, None);
            h.command = HarnessCommand {
                command: None,
                kind: Some(kind.into()),
            };
            let got = configured(Some(&h), Task::Check).unwrap();
            assert_eq!(
                (got.kind.as_str(), got.command),
                (kind, profiles::builtin(kind).unwrap())
            );
            assert_eq!(got.env, profiles::builtin_env(kind), "{kind}");
        }
        // A custom command keeps the kind's adapter and its own environment:
        // the built-in env does not follow it.
        let mut h = config(None, None);
        h.command = HarnessCommand {
            command: Some(v(&["my-agent", "--json"])),
            kind: Some("opencode".into()),
        };
        assert_eq!(
            configured(Some(&h), Task::Check).unwrap(),
            Harness {
                command: v(&["my-agent", "--json"]),
                kind: "opencode".into(),
                env: Env::new(),
                timeout: 900.0,
                attempts: 3,
            }
        );
        // No kind and no command is no agent; a task's own kind alone expands too.
        let mut none = config(None, None);
        none.command = HarnessCommand {
            command: None,
            kind: None,
        };
        assert_eq!(configured(Some(&none), Task::Check), None);
        let mut tasks = config(Some("plain"), None);
        tasks.tasks = Some(HarnessTasks {
            acceptance: Some(HarnessCommand {
                command: None,
                kind: Some("pi".into()),
            }),
            ..HarnessTasks::default()
        });
        assert_eq!(
            configured(Some(&tasks), Task::Acceptance).unwrap().command,
            profiles::builtin("pi").unwrap()
        );
        assert_eq!(
            configured(Some(&tasks), Task::Acceptance).unwrap().env,
            profiles::builtin_env("pi")
        );
        assert_eq!(configured(Some(&tasks), Task::Check).unwrap().kind, "plain");
    }

    #[test]
    fn an_empty_task_entry_falls_back_to_the_top_level_harness() {
        // An entry that sets neither kind nor command is as good as none: the
        // top-level harness applies (FR-023), with the top-level limits.
        let mut h = config(
            Some("claude"),
            Some(HarnessTasks {
                check: Some(HarnessCommand {
                    command: None,
                    kind: None,
                }),
                ..HarnessTasks::default()
            }),
        );
        h.timeout = Some(Timeout::Text("2m".into()));
        h.attempts = Some(2);
        assert_eq!(
            configured(Some(&h), Task::Check),
            Some(Harness {
                command: v(&["claude", "-p"]),
                kind: "claude".into(),
                env: Env::new(),
                timeout: 120.0,
                attempts: 2,
            })
        );
        // An entry that sets anything keeps meaning that task's own: a kind
        // alone expands to its built-in call, whatever the top level says.
        h.tasks = Some(HarnessTasks {
            check: Some(HarnessCommand {
                command: None,
                kind: Some("pi".into()),
            }),
            ..HarnessTasks::default()
        });
        assert_eq!(
            configured(Some(&h), Task::Check).unwrap().command,
            profiles::builtin("pi").unwrap()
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
