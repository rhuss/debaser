//! The built-in call of each agent profile (spec 015, FR-014; research R1).
//!
//! A profile is data, not a branch: one row per agent. Debaser appends only
//! the per-kind streaming flags it appends today; the project-specific tools
//! (test runners, package managers) stay an explicit `command`.

use crate::core::paths::Env;
use crate::plugins::harness::registry;

/// The prompt placeholder the built-in calls carry.
pub const PROMPT: &str = "Follow the instructions in {prompt_file}";

/// The argv that runs `kind` with no custom command, or `None` for `plain`
/// and for names debaser does not know.
///
/// The built-in calls run with the build tree, which holds merged third-party
/// patches, as their working directory, so they pin what that tree may widen:
/// claude loads only the user's own settings (`--setting-sources user`) and
/// starts no MCP servers (`--strict-mcp-config`), so a `.claude/settings.json`
/// or `.mcp.json` the tree carries cannot add hooks, permissions or servers;
/// codex pins its sandbox; opencode starts a private server (`--standalone`)
/// whose environment is this call's, where the tree's project config is
/// disabled ([`builtin_env`]): a `run` that attaches to the shared background
/// service instead reads that service's environment, and the pin never
/// reaches it (verified against OpenCode 2.5.1); pi ignores project-local
/// files (`--no-approve`), so a `.pi` directory the tree carries stays
/// unloaded whatever pi's saved trust says, even when a parent directory is
/// trusted (verified against pi 1.9.1).
pub fn builtin(kind: &str) -> Option<Vec<String>> {
    let argv: &[&str] = match kind {
        "claude" => &[
            "claude",
            "-p",
            PROMPT,
            "--allowedTools",
            "Read,Edit,Write,Grep,Glob",
            "--setting-sources",
            "user",
            "--strict-mcp-config",
        ],
        "codex" => &[
            "codex",
            "exec",
            "--sandbox",
            "workspace-write",
            "--skip-git-repo-check",
            PROMPT,
        ],
        "pi" => &[
            "pi",
            "-p",
            "--no-approve",
            "--tools",
            "read,edit,bash",
            "@{prompt_file}",
        ],
        "opencode" => &["opencode", "--standalone", "run", "--auto", PROMPT],
        _ => return None,
    };
    Some(argv.iter().map(|s| (*s).to_string()).collect())
}

/// Env vars the built-in call of `kind` adds to the child's environment, on
/// top of the one it inherits. opencode's CLI has no flag that skips a project
/// config, so its call sets `OPENCODE_CONFIG_PROJECT_DISABLE`, which makes
/// OpenCode ignore the build tree's `opencode.json` (commands, MCP servers);
/// `1` and `true` are the values OpenCode 2.5.1 reads as set. The pin reaches
/// the server only because the call runs one of its own (`--standalone`); a
/// shared background service keeps the environment it started with. A custom
/// `command` runs without these, so it keeps project config.
pub fn builtin_env(kind: &str) -> Env {
    let mut env = Env::new();
    if kind == "opencode" {
        env.insert("OPENCODE_CONFIG_PROJECT_DISABLE".into(), "1".into());
    }
    env
}

/// Every profile with a one-line description, in the adapters' order. `plain`
/// has no built-in call and says so.
pub fn known() -> &'static [(&'static str, &'static str)] {
    &[
        ("claude", "Claude Code: claude -p with read, edit, write, glob and grep"),
        ("codex", "Codex: codex exec in a workspace-write sandbox"),
        ("pi", "pi: pi -p --no-approve with the read, edit and bash tools"),
        ("opencode", "OpenCode: opencode --standalone run --auto"),
        ("plain", "plain: no built-in call; a command is required"),
    ]
}

/// The adapters' names, for messages that list the known kinds.
pub fn names() -> Vec<&'static str> {
    registry::names()
}

/// Whether `name` is a profile debaser ships.
pub fn is_known(name: &str) -> bool {
    registry::get(name).is_some()
}

/// A command line for people to read: arguments with no spaces or quoting
/// characters stand bare, the rest are double-quoted, as the display shows the
/// built-in calls.
pub fn join(argv: &[String]) -> String {
    argv.iter().map(|arg| quote(arg)).collect::<Vec<_>>().join(" ")
}

fn quote(arg: &str) -> String {
    let safe = !arg.is_empty()
        && arg
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_./:=,@{}".contains(c))
        // A shell would brace-expand `{a,b}` or `{1..3}` and expand a leading
        // `=` (zsh) or `~`.
        && !(arg.contains('{') && (arg.contains(',') || arg.contains("..")))
        && !arg.starts_with(['=', '~']);
    if safe {
        return arg.to_string();
    }
    // Double quotes do not stop history expansion of `!` in an interactive
    // shell; single quotes do.
    if arg.contains('!') {
        return format!("'{}'", arg.replace('\'', r"'\''"));
    }
    let mut out = String::from("\"");
    for c in arg.chars() {
        if matches!(c, '"' | '\\' | '$' | '`') {
            out.push('\\');
        }
        out.push(c);
    }
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(args: &[&str]) -> Vec<String> {
        args.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn every_named_agent_has_exactly_the_documented_builtin_call() {
        assert_eq!(
            builtin("claude").unwrap(),
            v(&[
                "claude",
                "-p",
                "Follow the instructions in {prompt_file}",
                "--allowedTools",
                "Read,Edit,Write,Grep,Glob",
                "--setting-sources",
                "user",
                "--strict-mcp-config"
            ])
        );
        assert_eq!(
            builtin("codex").unwrap(),
            v(&[
                "codex",
                "exec",
                "--sandbox",
                "workspace-write",
                "--skip-git-repo-check",
                "Follow the instructions in {prompt_file}"
            ])
        );
        assert_eq!(
            builtin("pi").unwrap(),
            v(&[
                "pi",
                "-p",
                "--no-approve",
                "--tools",
                "read,edit,bash",
                "@{prompt_file}"
            ])
        );
        assert_eq!(
            builtin("opencode").unwrap(),
            v(&[
                "opencode",
                "--standalone",
                "run",
                "--auto",
                "Follow the instructions in {prompt_file}"
            ])
        );
        assert_eq!(builtin("plain"), None);
        assert_eq!(builtin("nonsense"), None);
    }

    #[test]
    fn the_builtin_opencode_call_disables_project_config_and_no_other_call_does() {
        let opencode = builtin_env("opencode");
        assert_eq!(
            opencode.get("OPENCODE_CONFIG_PROJECT_DISABLE").map(String::as_str),
            Some("1")
        );
        for kind in ["claude", "codex", "pi", "plain", "nonsense"] {
            assert!(builtin_env(kind).is_empty(), "{kind}");
        }
    }

    #[test]
    fn the_known_profiles_are_listed_with_the_adapters_and_plain_has_no_call() {
        let names: Vec<&str> = known().iter().map(|(name, _)| *name).collect();
        assert_eq!(names, ["claude", "codex", "pi", "opencode", "plain"]);
        assert!(known().iter().all(|(_, line)| !line.is_empty()));
        for (name, _) in known() {
            assert!(is_known(name), "{name}");
            assert_eq!(builtin(name).is_some(), *name != "plain", "{name}");
        }
        assert_eq!(names, self::names());
    }

    #[test]
    fn a_command_line_quotes_only_what_needs_it() {
        assert_eq!(
            join(&builtin("claude").unwrap()),
            "claude -p \"Follow the instructions in {prompt_file}\" --allowedTools Read,Edit,Write,Grep,Glob --setting-sources user --strict-mcp-config"
        );
        assert_eq!(
            join(&builtin("pi").unwrap()),
            "pi -p --no-approve --tools read,edit,bash @{prompt_file}"
        );
        assert_eq!(
            join(&builtin("opencode").unwrap()),
            "opencode --standalone run --auto \"Follow the instructions in {prompt_file}\""
        );
        assert_eq!(
            join(&v(&["a b", "plain", "say \"hi\""])),
            "\"a b\" plain \"say \\\"hi\\\"\""
        );
        // Brace expansion, a leading `=` and history expansion stay literal.
        assert_eq!(
            join(&v(&["{a,b}", "x{1..3}", "=x", "a!b", "{prompt_file}"])),
            "\"{a,b}\" \"x{1..3}\" \"=x\" 'a!b' {prompt_file}"
        );
        assert_eq!(join(&v(&["it's!"])), r"'it'\''s!'");
        // Joining and splitting give back the same argv.
        for argv in [
            v(&["sh", "-c", "echo \"$HOME\" `x` \\ done"]),
            v(&["grep", "-E", r"\d+", "{a,b}"]),
            v(&["agent", "--label", ""]),
        ] {
            assert_eq!(
                crate::core::shellwords::split(&join(&argv)),
                Ok(argv.clone()),
                "{argv:?}"
            );
        }
    }
}
