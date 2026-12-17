//! The command-line entry point (port of `src/cli/main.ts`).
//!
//! The order is 0.1.2's and decides which error a bad command line shows:
//! `--dir`, then `--version` and help, then the command name, then the
//! checkout, debaser's directory and the patch list, then the command's
//! options, then (for commands that change something) the git version and the
//! run lock, after which the patch list is read again. The upgrade check
//! (`core::upgrade`) runs between the directory and the patch list; when it
//! refuses, a usage error in the command's options is shown instead.

use std::path::PathBuf;

use crate::ask::{Asker, NoTerminalAsker, TerminalAsker};
use crate::cli::args::{Opt, Verb, no_more, option, read, verb};
use crate::cli::commands;
use crate::cli::output::Output;
use crate::cli::usage::USAGE;
use crate::core::clock;
use crate::core::context::Context;
use crate::core::errors::{Error, Exit, Result, report_error};
use crate::core::lock;
use crate::core::patchlist;
use crate::core::paths::{Env, resolve_dir};
use crate::core::upgrade;
use crate::git::git::require_version;
use crate::git::query::RepoSnapshot;
use crate::github::gh::forget_pr_info;
use crate::live::event_log;
use crate::live::view::winsize;
use crate::proc::interrupt;

/// The version `--version` prints.
pub const VERSION: &str = env!("DEBASER_VERSION");

/// When the binary's sources were last compiled, in UTC, which
/// `--version --verbose` adds (`build.rs`).
pub const BUILT: &str = env!("DEBASER_BUILT");

/// What a command runs with from the process (0.1.2's `IO`).
pub struct Io {
    pub cwd: PathBuf,
    pub env: Env,
    pub output: Output,
    /// Standard input is a terminal, so questions can be asked.
    pub terminal: bool,
    /// Standard output is a terminal that takes colors and hyperlinks.
    pub color: bool,
    /// The terminal's width, when standard output is one.
    pub columns: Option<u16>,
}

/// Runs debaser with the process's arguments and returns the exit code.
pub fn main() -> i32 {
    // Test hook for tests/signals.rs: a process that waits to be interrupted.
    if std::env::var("DEBASER_TEST_FIXTURE").is_ok_and(|v| v == "signals") {
        return interrupt::fixture::run();
    }
    // Ctrl-C, a hangup or a kill end the run where it is: the run state stays
    // for `continue` or `rollback`, and the lock is released.
    interrupt::install_signal_thread();
    let env: Env = std::env::vars_os()
        .map(|(k, v)| (k.to_string_lossy().into_owned(), v.to_string_lossy().into_owned()))
        .collect();
    let stdout_terminal = is_terminal(libc::STDOUT_FILENO);
    let color = stdout_terminal
        && env.get("NO_COLOR").is_none_or(|v| v.is_empty())
        && env.get("TERM").is_none_or(|t| t != "dumb");
    let io = Io {
        cwd: std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")),
        env,
        output: Output::std(),
        // Off a terminal there is no one to ask: commands take the headless path
        // (FR-042's --trust-recipe hint, never pushing without --push).
        terminal: is_terminal(libc::STDIN_FILENO),
        color,
        columns: if stdout_terminal { columns() } else { None },
    };
    let argv: Vec<String> = std::env::args_os()
        .skip(1)
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    run(&argv, &io)
}

fn is_terminal(fd: i32) -> bool {
    // SAFETY: isatty only inspects the descriptor.
    unsafe { libc::isatty(fd) == 1 }
}

/// The width of the terminal on standard output.
fn columns() -> Option<u16> {
    winsize().map(|(_, cols)| cols).filter(|c| *c > 0)
}

/// Runs one command and returns its exit code (contracts/cli.md).
pub fn run(argv: &[String], io: &Io) -> i32 {
    forget_pr_info();
    let mut args = argv.to_vec();
    let dir = match option(&mut args, "dir") {
        Ok(dir) => dir,
        Err(e) => return fail(io, &e),
    };
    let command = if args.is_empty() { String::new() } else { args.remove(0) };
    match command.as_str() {
        "--version" | "-V" => {
            io.output.out(format!("debaser {VERSION}\n").as_bytes());
            // A second line only on request: scripts and the release checks
            // compare the first line exactly.
            if args.iter().any(|a| a == "--verbose") {
                io.output.out(format!("built: {BUILT} UTC\n").as_bytes());
            }
            return Exit::Ok.code();
        }
        "" => {
            io.output.err(format!("{USAGE}\n").as_bytes());
            return Exit::Usage.code();
        }
        "help" | "--help" | "-h" => {
            io.output.out(format!("{USAGE}\n").as_bytes());
            return Exit::Ok.code();
        }
        "--agent-help" => {
            io.output.out(include_str!("agent-help.md").as_bytes());
            return Exit::Ok.code();
        }
        _ => {}
    }
    let Some(verb) = verb(&command) else {
        return fail(io, &Error::Usage(format!("unknown command {command}")));
    };
    // `recipe schema` needs no repository, directory, lock or git, and skips
    // the 0.1.x check (FR-029).
    if verb.name == "recipe" && args.first().is_some_and(|a| a == "schema") {
        return match no_more(&args[1..]) {
            Ok(()) => {
                io.output.out(commands::recipe::SCHEMA.as_bytes());
                Exit::Ok.code()
            }
            Err(e) => fail(io, &e),
        };
    }
    // `import` runs without a repository: it clones one, or adopts the clone
    // it runs in and takes that clone's lock itself (spec 014, research R10).
    if verb.name == "import" {
        return match run_import(verb, dir.as_deref(), args, io) {
            Ok(exit) => exit.code(),
            Err(e) => fail(io, &e),
        };
    }
    match run_verb(verb, dir.as_deref(), args, io) {
        Ok(exit) => exit.code(),
        Err(e) => fail(io, &e),
    }
}

/// `debaser import`: its options, an asker for the terminal or none, and the
/// outcome printed as any command's (`--json` included).
fn run_import(verb: &Verb, dir: Option<&str>, mut args: Vec<String>, io: &Io) -> Result<Exit> {
    let options = read(verb, &mut args)?;
    no_more(&args)?;
    let asker: Box<dyn Asker> = if io.terminal {
        Box::new(TerminalAsker::stdin(io.output.clone()))
    } else {
        Box::new(NoTerminalAsker {
            offers_trust_recipe: false,
        })
    };
    let outcome = commands::import::run(&options, dir, &io.cwd, &io.env, asker.as_ref())?;
    let ctx = Context::new(io.cwd.clone(), io.cwd.clone(), io.env.clone(), io.output.clone(), asker);
    Ok(commands::end_plain(&ctx, verb, &options, &outcome))
}

fn fail(io: &Io, e: &Error) -> i32 {
    report_error(e, &io.output);
    e.exit().code()
}

fn run_verb(verb: &Verb, dir: Option<&str>, args: Vec<String>, io: &Io) -> Result<Exit> {
    // One git call tells the checkout and its git directory (R16).
    let snap = RepoSnapshot::load(&io.cwd)?;
    let repo = snap.top_level().to_path_buf();
    let dir = resolve_dir(dir, &io.env, &io.cwd, Some(snap.common_dir()))?;
    // State of debaser 0.1.x, or of a newer debaser, is refused before anything
    // reads or writes the directory (FR-018). A wrong command line is still
    // shown as the usage error it is, so the check is skipped for one.
    if let Err(refused) = upgrade::check(&dir) {
        let mut probe = args.clone();
        read(verb, &mut probe)?;
        no_more(&probe)?;
        return Err(refused);
    }
    let list = patchlist::load(&dir)?;
    let offers_trust_recipe = verb.has(Opt::TrustRecipe);
    let asker: Box<dyn Asker> = if io.terminal {
        Box::new(TerminalAsker::stdin(io.output.clone()))
    } else {
        Box::new(NoTerminalAsker { offers_trust_recipe })
    };
    let mut ctx = Context::new(repo.clone(), dir.clone(), io.env.clone(), io.output.clone(), asker);
    ctx.cwd = io.cwd.clone();
    ctx.list = list;
    let _ = ctx.snapshot.set(snap);
    ctx.offers_trust_recipe = offers_trust_recipe;
    ctx.color = io.color;
    ctx.columns = io.columns;
    // From here an error ends the view, or shows as a card on a terminal (0.1.2's session).
    let mut view = None;
    let mut held = None;
    let result = session(verb, &mut ctx, args, &mut view, &mut held);
    let ended = match result {
        Ok(exit) => Ok(exit),
        // A usage error prints no card. With a view running, 0.1.2 printed the
        // usage text, released the lock, and its exit hook put the terminal back last.
        Err(e @ Error::Usage(_)) => match view {
            Some(view) => {
                report_error(&e, &io.output);
                drop(held.take());
                view.abandon();
                Ok(e.exit())
            }
            None => Err(e),
        },
        Err(e) if commands::fail_view(&ctx, verb, view, &e) => Ok(e.exit()),
        Err(e) => Err(e),
    };
    // The lock is released last, after the outcome or error was shown.
    drop(held);
    ended
}

/// Reads the command's options, starts its view, takes the lock for a command
/// that changes something, and runs it.
fn session(
    verb: &Verb,
    ctx: &mut Context,
    mut args: Vec<String>,
    view: &mut Option<commands::Shown>,
    held: &mut Option<lock::Lock>,
) -> Result<Exit> {
    let options = read(verb, &mut args)?;
    no_more(&args)?;
    ctx.trust_recipe = options.trust_recipe;
    // Test hook: the run's events to a file, in place of a view (0.1.2's tests passed a sink).
    if let Some(path) = ctx.env.get(event_log::VAR).filter(|p| !p.is_empty()) {
        ctx.sink = Some(event_log::file_sink(PathBuf::from(path)));
    }
    *view = commands::start_view(ctx, verb, &options);
    if verb.locks {
        // A git too old for what debaser runs is refused at start, by every command that changes something.
        require_version(&ctx.home)?;
        *held = Some(lock::acquire(&ctx.dir, verb.name, &clock::now_iso())?);
        // Read afresh under the lock, so no other command's change is lost or reordered (FR-023).
        ctx.list = patchlist::load(&ctx.dir)?;
    }
    let outcome = commands::run(verb, ctx, &options)?;
    Ok(commands::end_view(ctx, verb, view.take(), &options, outcome))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::output::Captured;
    use crate::git::git::tests::Repo;
    use std::sync::{Arc, Mutex};

    fn io_in(cwd: PathBuf) -> (Io, Arc<Mutex<Captured>>) {
        let (output, buf) = Output::capture();
        let io = Io {
            cwd,
            env: Env::new(),
            output,
            terminal: false,
            color: false,
            columns: None,
        };
        (io, buf)
    }

    /// Exit code, stdout and stderr of `debaser <argv>` started in `cwd`.
    fn debaser(cwd: PathBuf, argv: &[&str]) -> (i32, String, String) {
        let (io, buf) = io_in(cwd);
        let argv: Vec<String> = argv.iter().map(|s| s.to_string()).collect();
        let code = run(&argv, &io);
        let got = buf.lock().unwrap();
        (code, got.stdout_text(), got.stderr_text())
    }

    fn outside() -> PathBuf {
        std::env::temp_dir()
    }

    #[test]
    fn version_prints_the_version_on_stdout() {
        for argv in [
            &["--version"][..],
            &["-V"],
            &["--dir", "x", "--version"],
            &["--dir=x", "-V", "more"],
        ] {
            assert_eq!(
                debaser(outside(), argv),
                (0, format!("debaser {VERSION}\n"), String::new()),
                "{argv:?}"
            );
        }
    }

    #[test]
    fn help_prints_the_usage_on_stdout_and_no_command_on_stderr() {
        for argv in [&["help"][..], &["--help"], &["-h"], &["--dir", "x", "help"]] {
            assert_eq!(
                debaser(outside(), argv),
                (0, format!("{USAGE}\n"), String::new()),
                "{argv:?}"
            );
        }
        assert_eq!(debaser(outside(), &[]), (1, String::new(), format!("{USAGE}\n")));
        assert_eq!(
            debaser(outside(), &["--dir", "x"]),
            (1, String::new(), format!("{USAGE}\n"))
        );
    }

    #[test]
    fn agent_help_is_discoverable_and_needs_no_repository() {
        let (code, out, err) = debaser(outside(), &["--help"]);
        assert_eq!(code, 0);
        assert!(err.is_empty(), "{err}");
        let option = "  --agent-help          show the agent workflow for adding a PR and rebuilding";
        assert!(out.lines().any(|line| line == option), "{out}");

        for argv in [&["--agent-help"][..], &["--dir", "nowhere", "--agent-help"]] {
            let (code, out, err) = debaser(outside(), argv);
            assert_eq!(code, 0, "{argv:?}: {err}");
            assert!(err.is_empty(), "{argv:?}: {err}");
            assert!(out.starts_with("# Using Debaser as a coding agent\n"));
            for command in [
                "debaser status --json",
                "debaser list --json",
                "debaser add '<PR URL>'",
                "debaser build --json",
                "debaser push <branch>",
            ] {
                assert!(out.contains(command), "missing {command}");
            }
        }
    }

    #[test]
    fn an_unknown_command_is_a_usage_error() {
        for (argv, message) in [
            (&["frob"][..], "unknown command frob"),
            (&["rebuild"], "unknown command rebuild"),
            // 0.1.2 looked commands up in a plain object, where these crashed.
            (&["toString"], "unknown command toString"),
            (&["--dir"], "--dir needs a value"),
            (&["--json"], "unknown command --json"),
        ] {
            assert_eq!(
                debaser(outside(), argv),
                (1, String::new(), format!("debaser: {message}\n{USAGE}\n")),
                "{argv:?}"
            );
        }
    }

    #[test]
    fn the_usage_names_verbose_for_every_command_with_a_live_view() {
        let (code, out, _) = debaser(outside(), &["--help"]);
        assert_eq!(code, 0);
        for command in ["build [", "rebase [", "rebase --skip-branch", "continue"] {
            let line = out.lines().find(|l| l.starts_with(&format!("  {command}"))).unwrap();
            assert!(line.contains("[--verbose]"), "{line}");
        }
        // Spec 013: `status` takes it too, and the live view's end says what it does.
        assert!(out.lines().any(|l| l.starts_with("  status --verbose ")), "{out}");
        assert!(out.contains("At the end, the live view says what needs you; --verbose prints the details.\n"));
    }

    #[test]
    fn recipe_schema_needs_no_repository_and_takes_no_arguments() {
        let schema = commands::recipe::SCHEMA.to_string();
        assert_eq!(
            debaser(outside(), &["recipe", "schema"]),
            (0, schema.clone(), String::new())
        );
        assert_eq!(
            debaser(outside(), &["--dir", "nowhere", "recipe", "schema"]),
            (0, schema, String::new())
        );
        for (argv, extra) in [
            (&["recipe", "schema", "--json"][..], "--json"),
            (&["recipe", "schema", "a", "b"], "a b"),
        ] {
            assert_eq!(
                debaser(outside(), argv),
                (1, String::new(), format!("debaser: unexpected {extra}\n{USAGE}\n")),
                "{argv:?}"
            );
        }
    }

    #[test]
    fn a_command_outside_a_repository_is_refused_before_its_options_are_read() {
        let dir = std::env::temp_dir().join(format!("debaser-main-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(
            debaser(dir.clone(), &["list", "--bogus"]),
            (1, String::new(), "debaser: not inside a git repository\n".into())
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_command_s_options_are_checked_against_what_it_accepts() {
        let repo = Repo::new("main");
        for (argv, message) in [
            (&["status", "--push"][..], "unexpected --push"),
            (
                &["build", "--rebase", "sometimes"],
                "--rebase must be one of all, conflicting, off",
            ),
            (&["recipe", "--trust-recipe"], "unexpected --trust-recipe"),
            (&["remove", "--reason"], "--reason needs a value"),
            (&["list", "extra"], "unexpected extra"),
        ] {
            assert_eq!(
                debaser(repo.dir.clone(), argv),
                (1, String::new(), format!("debaser: {message}\n{USAGE}\n")),
                "{argv:?}"
            );
        }
    }

    #[test]
    fn the_directory_comes_from_dir_in_both_forms_and_a_broken_patch_list_is_reported() {
        let repo = Repo::new("main-dir");
        let dir = repo.dir.join("elsewhere");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("patches.json"), "{").unwrap();
        let path = dir.join("patches.json").display().to_string();
        for argv in [&["list", "--dir", "elsewhere"][..], &["--dir=elsewhere", "list"]] {
            let (code, out, err) = debaser(repo.dir.clone(), argv);
            assert_eq!((code, out.as_str()), (1, ""), "{argv:?}");
            assert!(err.starts_with(&format!("debaser: {path}: ")), "{err}");
        }
    }
}
