//! Command-line arguments (port of `src/cli/args.ts` and the option reader of
//! `src/cli/commands/index.ts:63-122`, R4).
//!
//! The reader works like 0.1.2's: each option a verb accepts is taken out of the
//! argument list wherever it stands (`--name value` or `--name=value`, the first
//! occurrence only), in a fixed order; then up to the verb's number of
//! positionals is taken from the front; anything left is a usage error.

use crate::core::errors::{Error, Result};
use crate::core::patchlist::RebaseMode;

/// `--name value` or `--name=value` from `args`, removed; `None` when absent.
pub fn option(args: &mut Vec<String>, name: &str) -> Result<Option<String>> {
    let long = format!("--{name}");
    let prefix = format!("--{name}=");
    for i in 0..args.len() {
        if args[i] == long {
            if i + 1 >= args.len() {
                return Err(Error::Usage(format!("--{name} needs a value")));
            }
            let value = args.remove(i + 1);
            args.remove(i);
            return Ok(Some(value));
        }
        if let Some(value) = args[i].strip_prefix(&prefix) {
            let value = value.to_string();
            args.remove(i);
            return Ok(Some(value));
        }
    }
    Ok(None)
}

/// Whether `--name` is in `args`, removing its first occurrence.
pub fn flag(args: &mut Vec<String>, name: &str) -> bool {
    let long = format!("--{name}");
    match args.iter().position(|a| *a == long) {
        Some(i) => {
            args.remove(i);
            true
        }
        None => false,
    }
}

/// Refuses anything left over.
pub fn no_more(args: &[String]) -> Result<()> {
    if args.is_empty() {
        Ok(())
    } else {
        Err(Error::Usage(format!("unexpected {}", args.join(" "))))
    }
}

/// The options of every verb (the union of 0.1.2's `Options`). `index` stays
/// the text given, because `remove` checks it after its other checks.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Options {
    /// The global `--dir`.
    pub dir: Option<String>,
    pub json: bool,
    pub verbose: bool,
    pub push: bool,
    pub rebase: Option<RebaseMode>,
    pub in_worktree: bool,
    pub trust_recipe: bool,
    pub skip_branch: bool,
    pub fetch: bool,
    pub retired: bool,
    pub yes: bool,
    pub propose: bool,
    /// `build --publish`: publish the build without asking (spec 009).
    pub publish: bool,
    /// `--adopt`: consent to replace what debaser did not publish; implies `--publish`.
    pub adopt: bool,
    /// `--accept-fixes` on `build`, `rebase` and `push`: the agent's fixes of
    /// the branches they push count as accepted, without asking (spec 013, FR-017).
    pub accept_fixes: bool,
    /// `pin --clear`: follow the upstream branch head again (spec 014);
    /// `substitute --clear`: use the original PR again.
    pub clear: bool,
    /// `export --output <file>` (spec 014).
    pub output: Option<String>,
    /// `import --into <dir>`: where to clone (spec 014).
    pub into: Option<String>,
    /// `import --branch <name>`: the integration branch (spec 014).
    pub branch: Option<String>,
    /// `substitute --handoff`: print the note for the PR's maintainer.
    pub handoff: bool,
    pub index: Option<String>,
    pub reason: Option<String>,
    pub description: Option<String>,
    pub pin: Option<String>,
    pub upstream: Option<String>,
    pub after: Option<String>,
    pub before: Option<String>,
    pub positionals: Vec<String>,
}

/// One option a verb may accept.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Opt {
    Push,
    Rebase,
    InWorktree,
    Verbose,
    Json,
    TrustRecipe,
    Fetch,
    SkipBranch,
    Retired,
    Pin,
    Upstream,
    Reason,
    Index,
    Description,
    After,
    Before,
    Propose,
    Yes,
    Publish,
    Adopt,
    AcceptFixes,
    Clear,
    Output,
    Into,
    Branch,
    Handoff,
}

/// A command and what it accepts.
#[derive(Debug, PartialEq, Eq)]
pub struct Verb {
    pub name: &'static str,
    pub accepts: &'static [Opt],
    /// How many positional arguments it takes at most.
    pub positionals: usize,
    /// It changes the checkout or debaser's files, so it takes the run lock (contracts/cli.md).
    pub locks: bool,
}

impl Verb {
    pub fn has(&self, o: Opt) -> bool {
        self.accepts.contains(&o)
    }
}

use Opt::*;

/// Every command, as `src/cli/commands/index.ts:110-122` lists them, plus
/// `push` (spec 013), `substitute`, `pin`, `export` and `import` (spec 014), and `config`
/// (spec 015).
pub const VERBS: [Verb; 18] = [
    Verb {
        name: "add",
        accepts: &[Pin, Upstream, Description, After, Before],
        positionals: 2,
        locks: true,
    },
    Verb {
        name: "remove",
        accepts: &[Reason, Index],
        positionals: 1,
        locks: true,
    },
    Verb {
        name: "substitute",
        accepts: &[Clear, Handoff],
        positionals: 2,
        locks: true,
    },
    Verb {
        name: "move",
        accepts: &[After, Before, Propose, Yes, Fetch],
        positionals: 1,
        locks: true,
    },
    Verb {
        name: "list",
        accepts: &[Retired, Verbose, Json],
        positionals: 0,
        locks: false,
    },
    Verb {
        name: "build",
        accepts: &[
            Push,
            Rebase,
            InWorktree,
            TrustRecipe,
            Verbose,
            Json,
            Publish,
            Adopt,
            AcceptFixes,
        ],
        positionals: 0,
        locks: true,
    },
    Verb {
        name: "rebase",
        accepts: &[
            Push,
            Rebase,
            InWorktree,
            TrustRecipe,
            Verbose,
            Json,
            SkipBranch,
            AcceptFixes,
        ],
        positionals: 0,
        locks: true,
    },
    Verb {
        name: "continue",
        accepts: &[SkipBranch, Verbose, TrustRecipe],
        positionals: 0,
        locks: true,
    },
    Verb {
        name: "rollback",
        accepts: &[Verbose],
        positionals: 0,
        locks: true,
    },
    Verb {
        name: "publish",
        accepts: &[Adopt, Json],
        positionals: 0,
        locks: true,
    },
    // Branch names, as many as given; the read stops at the first option.
    Verb {
        name: "push",
        accepts: &[AcceptFixes],
        positionals: usize::MAX,
        locks: true,
    },
    Verb {
        name: "status",
        accepts: &[Fetch, Json, Verbose],
        positionals: 0,
        locks: false,
    },
    Verb {
        name: "recipe",
        accepts: &[Json],
        positionals: 0,
        locks: false,
    },
    Verb {
        name: "trust",
        accepts: &[],
        positionals: 0,
        locks: true,
    },
    Verb {
        name: "pin",
        accepts: &[Clear, Json],
        positionals: 1,
        locks: true,
    },
    // Read only: no lock, no fetch.
    Verb {
        name: "export",
        accepts: &[Output],
        positionals: 0,
        locks: false,
    },
    // Runs without a repository; takes the lock itself when it adopts a clone.
    Verb {
        name: "import",
        accepts: &[Into, Branch, Yes, Json],
        positionals: 1,
        locks: false,
    },
    // `config [<key path>]`, `config set <key> <value>`, `config unset <key>`.
    // Reading takes no lock; `set`/`unset` take it themselves (spec 015, R5).
    Verb {
        name: "config",
        accepts: &[Json],
        positionals: 3,
        locks: false,
    },
];

/// The command named `name`.
pub fn verb(name: &str) -> Option<&'static Verb> {
    VERBS.iter().find(|v| v.name == name)
}

/// Reads the options `verb` accepts out of `args`, then its positionals from
/// the front; what remains is left in `args` for [`no_more`].
pub fn read(verb: &Verb, args: &mut Vec<String>) -> Result<Options> {
    let has = |o| verb.has(o);
    let flag_if = |args: &mut Vec<String>, o, name| has(o) && flag(args, name);
    let option_if = |args: &mut Vec<String>, o, name| if has(o) { option(args, name) } else { Ok(None) };
    // The order of 0.1.2's reader, which decides what an ambiguous line means.
    let mut o = Options {
        push: flag_if(args, Push, "push"),
        in_worktree: flag_if(args, InWorktree, "in-worktree"),
        verbose: flag_if(args, Verbose, "verbose"),
        json: flag_if(args, Json, "json"),
        trust_recipe: flag_if(args, TrustRecipe, "trust-recipe"),
        fetch: flag_if(args, Fetch, "fetch"),
        skip_branch: flag_if(args, SkipBranch, "skip-branch"),
        retired: flag_if(args, Retired, "retired"),
        pin: option_if(args, Pin, "pin")?,
        upstream: option_if(args, Upstream, "upstream")?,
        reason: option_if(args, Reason, "reason")?,
        index: option_if(args, Index, "index")?,
        description: option_if(args, Description, "description")?,
        after: option_if(args, After, "after")?,
        before: option_if(args, Before, "before")?,
        propose: flag_if(args, Propose, "propose"),
        yes: flag_if(args, Yes, "yes"),
        publish: flag_if(args, Publish, "publish"),
        adopt: flag_if(args, Adopt, "adopt"),
        accept_fixes: flag_if(args, AcceptFixes, "accept-fixes"),
        clear: flag_if(args, Clear, "clear"),
        output: option_if(args, Output, "output")?,
        into: option_if(args, Into, "into")?,
        branch: option_if(args, Branch, "branch")?,
        handoff: flag_if(args, Handoff, "handoff"),
        ..Options::default()
    };
    if let Some(mode) = option_if(args, Rebase, "rebase")? {
        let Some(m) = RebaseMode::parse(&mode) else {
            let modes: Vec<&str> = RebaseMode::ALL.iter().map(|m| m.as_str()).collect();
            return Err(Error::Usage(format!("--rebase must be one of {}", modes.join(", "))));
        };
        o.rebase = Some(m);
    }
    while o.positionals.len() < verb.positionals && !args.is_empty() && !args[0].starts_with("--") {
        o.positionals.push(args.remove(0));
    }
    Ok(o)
}

/// The arguments that end before any command runs: `--version`, help, or none.
pub fn is_builtin(command: &str) -> bool {
    matches!(
        command,
        "" | "help" | "--help" | "-h" | "--agent-help" | "--version" | "-V"
    )
}

/// The command and its options from the whole argument list: the global
/// `--dir` (anywhere), the command, and the options the command accepts. For
/// built-ins and no command, the command is returned as given (empty for
/// none) and the rest is not read.
pub fn parse(argv: &[String]) -> Result<(String, Options)> {
    let mut args = argv.to_vec();
    let dir = option(&mut args, "dir")?;
    let command = if args.is_empty() { String::new() } else { args.remove(0) };
    let mut o = match verb(&command) {
        Some(v) => {
            let o = read(v, &mut args)?;
            no_more(&args)?;
            o
        }
        None if is_builtin(&command) => Options::default(),
        None => return Err(Error::Usage(format!("unknown command {command}"))),
    };
    o.dir = dir;
    Ok((command, o))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    fn usage(r: Result<impl std::fmt::Debug>) -> String {
        match r {
            Err(Error::Usage(m)) => m,
            other => panic!("not a usage error: {other:?}"),
        }
    }

    #[test]
    fn an_option_takes_the_next_argument_or_the_text_after_the_equals_sign() {
        let mut args = strings(&["a", "--dir", "x", "b"]);
        assert_eq!(option(&mut args, "dir").unwrap().as_deref(), Some("x"));
        assert_eq!(args, ["a", "b"]);
        let mut args = strings(&["--dir=x=y", "b"]);
        assert_eq!(option(&mut args, "dir").unwrap().as_deref(), Some("x=y"));
        assert_eq!(args, ["b"]);
        let mut args = strings(&["--dir="]);
        assert_eq!(option(&mut args, "dir").unwrap().as_deref(), Some(""));
        let mut args = strings(&["--directory", "x"]);
        assert_eq!(option(&mut args, "dir").unwrap(), None);
        assert_eq!(args, ["--directory", "x"]);
    }

    #[test]
    fn an_option_at_the_end_needs_a_value() {
        assert_eq!(
            usage(option(&mut strings(&["list", "--dir"]), "dir")),
            "--dir needs a value"
        );
        // The next argument is the value even when it looks like an option.
        let mut args = strings(&["--reason", "--json"]);
        assert_eq!(option(&mut args, "reason").unwrap().as_deref(), Some("--json"));
    }

    #[test]
    fn a_flag_removes_its_first_occurrence_only() {
        let mut args = strings(&["--json", "x", "--json"]);
        assert!(flag(&mut args, "json"));
        assert_eq!(args, ["x", "--json"]);
        assert!(!flag(&mut strings(&["--json=1"]), "json"));
        assert_eq!(usage(no_more(&args)), "unexpected x --json");
        assert!(no_more(&[]).is_ok());
    }

    #[test]
    fn a_verb_reads_only_the_options_it_accepts() {
        let list = verb("list").unwrap();
        let mut args = strings(&["--json", "--push", "--retired"]);
        let o = read(list, &mut args).unwrap();
        assert!(o.json && o.retired && !o.push);
        assert_eq!(usage(no_more(&args)), "unexpected --push");
        let mut args = strings(&["--reason", "gone"]);
        read(verb("trust").unwrap(), &mut args).unwrap();
        assert_eq!(args, ["--reason", "gone"]);
    }

    #[test]
    fn positionals_come_from_the_front_up_to_the_verb_s_count() {
        let add = verb("add").unwrap();
        let mut args = strings(&["123", "--pin", "abc", "my fix", "extra"]);
        let o = read(add, &mut args).unwrap();
        assert_eq!(o.positionals, ["123", "my fix"]);
        assert_eq!(o.pin.as_deref(), Some("abc"));
        assert_eq!(args, ["extra"]);
        // An unknown option in front stops the positionals.
        let mut args = strings(&["--bogus", "123"]);
        assert!(read(add, &mut args).unwrap().positionals.is_empty());
        assert_eq!(usage(no_more(&args)), "unexpected --bogus 123");
    }

    #[test]
    fn rebase_takes_one_of_the_three_modes() {
        let build = verb("build").unwrap();
        let o = read(build, &mut strings(&["--rebase=conflicting"])).unwrap();
        assert_eq!(o.rebase, Some(RebaseMode::Conflicting));
        assert_eq!(
            usage(read(build, &mut strings(&["--rebase", "sometimes"]))),
            "--rebase must be one of all, conflicting, off"
        );
        // A verb without --rebase leaves it for the leftover check.
        let mut args = strings(&["--rebase", "all"]);
        read(verb("continue").unwrap(), &mut args).unwrap();
        assert_eq!(args, ["--rebase", "all"]);
    }

    #[test]
    fn options_are_read_in_0_1_2_s_order() {
        // --pin is read before --description, so `--description --pin x` leaves
        // --description without a value.
        assert_eq!(
            usage(read(
                verb("add").unwrap(),
                &mut strings(&["1", "--description", "--pin", "x"])
            )),
            "--description needs a value"
        );
        // --index is text: remove checks it after its other checks.
        let o = read(
            verb("remove").unwrap(),
            &mut strings(&["--index", "x", "--reason", "r"]),
        )
        .unwrap();
        assert_eq!((o.index.as_deref(), o.reason.as_deref()), (Some("x"), Some("r")));
    }

    #[test]
    fn the_whole_line_gives_the_command_and_its_options() {
        let (command, o) = parse(&strings(&["list", "--dir", "d", "--json"])).unwrap();
        assert_eq!((command.as_str(), o.dir.as_deref(), o.json), ("list", Some("d"), true));
        let (command, o) = parse(&strings(&["--dir=d", "--version", "ignored"])).unwrap();
        assert_eq!((command.as_str(), o.dir.as_deref()), ("--version", Some("d")));
        assert_eq!(parse(&[]).unwrap().0, "");
        assert_eq!(usage(parse(&strings(&["rebuild"]))), "unknown command rebuild");
        assert_eq!(usage(parse(&strings(&["status", "--push"]))), "unexpected --push");
        // Spec 013: `status --verbose` shows the hints for each branch.
        assert!(parse(&strings(&["status", "--verbose"])).unwrap().1.verbose);
        assert_eq!(usage(parse(&strings(&["--dir"]))), "--dir needs a value");
    }

    #[test]
    fn publish_and_adopt_go_with_build_and_publish_only() {
        let o = read(verb("build").unwrap(), &mut strings(&["--adopt", "--publish"])).unwrap();
        assert!(o.publish && o.adopt);
        let o = read(verb("publish").unwrap(), &mut strings(&["--json", "--adopt"])).unwrap();
        assert!(o.json && o.adopt && !o.publish);
        for name in ["rebase", "continue"] {
            assert_eq!(
                usage(parse(&strings(&[name, "--publish"]))),
                "unexpected --publish",
                "{name}"
            );
            assert_eq!(
                usage(parse(&strings(&[name, "--adopt"]))),
                "unexpected --adopt",
                "{name}"
            );
        }
        assert_eq!(usage(parse(&strings(&["publish", "--push"]))), "unexpected --push");
        assert_eq!(usage(parse(&strings(&["publish", "x"]))), "unexpected x");
    }

    /// Spec 013, FR-017: `--accept-fixes` on `build` and `rebase`, not on
    /// the other commands.
    #[test]
    fn accept_fixes_goes_with_build_and_rebase() {
        for name in ["build", "rebase"] {
            let o = read(verb(name).unwrap(), &mut strings(&["--push", "--accept-fixes"])).unwrap();
            assert!(o.push && o.accept_fixes, "{name}");
            assert!(!read(verb(name).unwrap(), &mut strings(&[])).unwrap().accept_fixes);
        }
        for name in ["continue", "status", "publish", "rollback"] {
            assert_eq!(
                usage(parse(&strings(&[name, "--accept-fixes"]))),
                "unexpected --accept-fixes",
                "{name}"
            );
        }
    }

    #[test]
    fn the_verbs_that_change_something_take_the_lock() {
        let locking: Vec<&str> = VERBS.iter().filter(|v| v.locks).map(|v| v.name).collect();
        assert_eq!(
            locking,
            [
                "add",
                "remove",
                "substitute",
                "move",
                "build",
                "rebase",
                "continue",
                "rollback",
                "publish",
                "push",
                "trust",
                "pin"
            ]
        );
    }

    /// Spec 014: `pin` takes one ref, `--clear` and `--json`.
    #[test]
    fn pin_takes_a_ref_clear_and_json() {
        let (command, o) = parse(&strings(&["pin", "v1.2.3", "--json"])).unwrap();
        assert_eq!(
            (command.as_str(), o.positionals.as_slice(), o.json),
            ("pin", &["v1.2.3".to_string()][..], true)
        );
        let (_, o) = parse(&strings(&["pin", "--clear"])).unwrap();
        assert!(o.clear && o.positionals.is_empty());
        assert_eq!(usage(parse(&strings(&["pin", "a", "b"]))), "unexpected b");
        assert_eq!(usage(parse(&strings(&["pin", "--fetch"]))), "unexpected --fetch");
    }

    /// Spec 013: `push` takes branch names and `--accept-fixes`, nothing else.
    #[test]
    fn push_takes_branch_names_and_accept_fixes() {
        let (command, o) = parse(&strings(&["push"])).unwrap();
        assert_eq!(
            (command.as_str(), o.positionals.len(), o.accept_fixes),
            ("push", 0, false)
        );
        let (_, o) = parse(&strings(&["push", "a", "b"])).unwrap();
        assert_eq!(o.positionals, ["a", "b"]);
        let (_, o) = parse(&strings(&["push", "--accept-fixes", "a"])).unwrap();
        assert_eq!(
            (o.positionals.as_slice(), o.accept_fixes),
            (&["a".to_string()][..], true)
        );
        let (_, o) = parse(&strings(&["push", "a", "--accept-fixes", "b"])).unwrap();
        assert_eq!((o.positionals.len(), o.accept_fixes), (2, true));
        assert_eq!(usage(parse(&strings(&["push", "--json"]))), "unexpected --json");
        assert_eq!(usage(parse(&strings(&["push", "--fetch"]))), "unexpected --fetch");
        assert_eq!(usage(parse(&strings(&["push", "a", "--push"]))), "unexpected --push");
    }
}
