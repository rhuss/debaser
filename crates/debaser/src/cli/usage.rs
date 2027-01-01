//! The usage text: `src/cli/usage.ts` (0.1.2) byte for byte, plus the
//! `recipe schema` line (FR-002a, FR-029) and the publish lines of spec 009
//! (`build --publish [--adopt]` and `publish [--adopt] [--json]`), plus the
//! `--agent-help` option, plus the lines of spec 013 (`--accept-fixes`,
//! `push`, `status --verbose` and the end of the live view). The parity
//! runner removes these whole lines.

/// The text `debaser --help` prints.
pub const USAGE: &str = r#"usage: debaser [--dir <path>] <command> [options]

commands:
  add <source> [description] [--description <text>] [--pin <sha>]
          [--upstream owner/repo] [--after <patch> | --before <patch>]
                        add a patch: 123, #123, owner/repo#12, a PR URL,
                        owner/repo:branch, a tree URL, <git url>#branch=<name>
                        or a local branch name; --after/--before insert it
                        there instead of at the end
  remove <source> --reason <text>
  remove --index <n> --reason <text>
                        retire a patch by source, or with --index by its
                        position in list (3); a bare number stays a PR
  substitute <pr> <branch> | --clear | --handoff
  move <patch> --after <patch> | --before <patch>
                        change the merge order; <patch> is a position as in
                        list (3) or a source (#12 is PR 12)
  move                  reorder with numbered prompts on a terminal
  move --propose [--fetch] [--yes]
                        test-merge the patches in memory and propose an order
                        with fewer conflicts; --yes applies it without asking
  list [--verbose] [--retired] [--json]
                        show the patches; --verbose or --retired adds the
                        retired ones
  build [--verbose] [--push] [--rebase all|conflicting|off] [--in-worktree]
          [--trust-recipe] [--json]
                        rebase own branches, merge the patches onto upstream,
                        run the recipe's checks and install the artifact
  build --publish [--adopt]
                        also publish the build to the patch list's publish
                        target; --adopt replaces what debaser did not publish
  build --accept-fixes  with a push, also push own branches whose checks the
                        agent fixed; their fixes count as accepted
  rebase [--verbose] [--push] [--rebase all|conflicting] [--in-worktree]
          [--trust-recipe] [--json]
                        only rebase own branches onto upstream
  rebase --skip-branch [--verbose]
                        give up the branch a rebase run stopped at
  rebase --accept-fixes
                        the same for rebase --push
  continue [--skip-branch] [--trust-recipe] [--verbose]
                        resume a stopped run
  rollback [--verbose]  return to the last successful build
  publish [--adopt] [--json]
                        publish the last build to the publish target
  push [--accept-fixes] [<branch>...]
                        push the rebased own branches and the build branch
                        that wait for a push; naming a branch accepts its
                        agent fixes, --accept-fixes accepts them all
  status [--fetch] [--json]
                        show each patch's state and how far upstream moved
  status --verbose      show the hints for each branch
  recipe [--json]       print the effective recipe and the layer of each value
  recipe schema         print the JSON Schema of recipe files
  trust                 trust the recipe committed in the project's repository
  pin [<tag>|<commit>] [--json]
                        build on an upstream tag or commit instead of the
                        branch head; without one, show the pin
  pin --clear           follow the upstream branch head again
  export [--output <file>]
                        write the patch list as one file others can import
  import <file> [--into <dir>] [--branch <name>] [--yes] [--json]
                        create a patch list from an exported file, cloning
                        upstream outside a clone; prints what to run next
  config [<key path>] [--json]
                        show every setting, its value and whether it is a
                        built-in default or set
  config set <key> <value>
                        change one setting; a command is split like a shell
                        command line
  config unset <key>    return one setting to its built-in default

options:
  --dir <path>          debaser's directory (default: <git-common-dir>/debaser,
                        or DEBASER_DIR)
  --version, --help
  --agent-help          show the agent workflow for adding a PR and rebuilding

build, continue and rollback work in the build directory (patch list "tree",
default ../<checkout>-debaser), never in the checkout they are started from.

On a terminal, build, rebase and continue show a live view; --verbose pins
it above the full log. rollback shows its steps, and with --verbose the
install's output instead.
At the end, the live view says what needs you; --verbose prints the details.

exit codes: 0 success, 1 usage or precondition error, 2 merge or rebase
conflict, 3 a step fails only on the patched tree, 4 upstream is broken,
5 the harness ran out of attempts, 6 an acceptance check fails,
129/130/143 ended by SIGHUP/SIGINT/SIGTERM."#;

#[cfg(test)]
mod tests {
    use super::USAGE;

    /// The one line the port adds to 0.1.2's usage (FR-002a c), once and right
    /// after the `recipe [--json]` entry (contracts/recipe-v2.md). The parity
    /// runner drops this line before comparing, so only this test pins it.
    #[test]
    fn the_recipe_schema_line_follows_the_recipe_entry_once() {
        assert!(USAGE.contains(concat!(
            "  recipe [--json]       print the effective recipe and the layer of each value\n",
            "  recipe schema         print the JSON Schema of recipe files\n",
        )));
        assert_eq!(USAGE.matches("recipe schema").count(), 1);
    }

    /// The publish lines (spec 009) are whole lines right after the `build`
    /// and `rollback` entries, so removing them gives 0.1.2's text back; the
    /// parity runner removes them, so only this test pins them.
    #[test]
    fn the_publish_lines_follow_the_build_and_rollback_entries() {
        assert!(USAGE.contains(concat!(
            "                        run the recipe's checks and install the artifact\n",
            "  build --publish [--adopt]\n",
            "                        also publish the build to the patch list's publish\n",
            "                        target; --adopt replaces what debaser did not publish\n",
            "  build --accept-fixes",
        )));
        assert!(USAGE.contains(concat!(
            "  rollback [--verbose]  return to the last successful build\n",
            "  publish [--adopt] [--json]\n",
            "                        publish the last build to the publish target\n",
            "  push [--accept-fixes]",
        )));
        for line in USAGE.lines().filter(|l| l.contains("publish")) {
            assert!(line.len() <= 80, "{line}");
        }
    }

    /// The lines of spec 013 (contracts/cli.md "Help") are whole lines right
    /// after the entries they extend, so removing them gives 0.1.2's text
    /// back; the parity runner removes them, so only this test pins them.
    #[test]
    fn the_accept_fixes_and_status_verbose_lines_follow_their_entries() {
        assert!(USAGE.contains(concat!(
            "                        target; --adopt replaces what debaser did not publish\n",
            "  build --accept-fixes  with a push, also push own branches whose checks the\n",
            "                        agent fixed; their fixes count as accepted\n",
            "  rebase [--verbose]",
        )));
        assert!(USAGE.contains(concat!(
            "                        give up the branch a rebase run stopped at\n",
            "  rebase --accept-fixes\n",
            "                        the same for rebase --push\n",
            "  continue [",
        )));
        assert!(USAGE.contains(concat!(
            "                        publish the last build to the publish target\n",
            "  push [--accept-fixes] [<branch>...]\n",
            "                        push the rebased own branches and the build branch\n",
            "                        that wait for a push; naming a branch accepts its\n",
            "                        agent fixes, --accept-fixes accepts them all\n",
            "  status [--fetch]",
        )));
        assert!(USAGE.contains(concat!(
            "                        show each patch's state and how far upstream moved\n",
            "  status --verbose      show the hints for each branch\n",
            "  recipe [--json]",
        )));
        assert!(USAGE.contains(concat!(
            "install's output instead.\n",
            "At the end, the live view says what needs you; --verbose prints the details.\n",
            "\nexit codes:",
        )));
        for line in USAGE.lines() {
            assert!(line.chars().count() <= 80, "{line}");
        }
    }
}
